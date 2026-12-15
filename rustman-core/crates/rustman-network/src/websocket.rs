use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use async_tungstenite::tokio::ConnectStream;
use async_tungstenite::tungstenite::client::IntoClientRequest;
use async_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use async_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use async_tungstenite::tungstenite::protocol::CloseFrame;
use async_tungstenite::tungstenite::Message;
use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use super::state_events::{emit_connection_state, try_emit_connection_state};
use rustman_protocol_api::endpoint::validate_websocket_endpoint;
use rustman_protocol_api::{
    ConnectionState, ProtocolAdapter, ProtocolConfig, ProtocolError, ProtocolEvent, ProtocolKind,
    ProtocolOperation, SessionId, WebSocketConnectionConfig, WebSocketMessage,
};

const MAX_CONFIGURED_MESSAGE_BYTES: u64 = 64 * 1024 * 1024;
const OUTBOUND_CAPACITY: usize = 32;

struct OutboundMessage {
    message: Message,
    acknowledge: oneshot::Sender<Result<(), String>>,
}

struct WebSocketSession {
    outbound: mpsc::Sender<OutboundMessage>,
    cancellation: CancellationToken,
    task: AbortOnDropHandle<()>,
    max_message_bytes: u64,
}

#[derive(Default)]
pub struct WebSocketAdapter {
    sessions: HashMap<SessionId, WebSocketSession>,
}

#[async_trait]
impl ProtocolAdapter for WebSocketAdapter {
    fn kind(&self) -> ProtocolKind {
        ProtocolKind::WebSocket
    }

    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        let ProtocolConfig::WebSocket(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "Adapter configuration mismatch".into(),
            ));
        };
        validate_websocket_connection_config(config)
    }

    fn validate_operation(&self, operation: &ProtocolOperation) -> Result<(), ProtocolError> {
        let ProtocolOperation::WebSocketSend { message } = operation else {
            return Err(ProtocolError::InvalidConfiguration(
                "WebSocket adapter received a non-WebSocket operation".into(),
            ));
        };
        validate_control_message(message)
    }

    async fn connect(
        &mut self,
        session_id: SessionId,
        config: ProtocolConfig,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        crate::install_tls_provider();
        if self.sessions.contains_key(&session_id) {
            return Err(ProtocolError::SessionAlreadyExists(
                session_id.as_str().to_string(),
            ));
        }
        let ProtocolConfig::WebSocket(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "WebSocket adapter received a non-WebSocket configuration".into(),
            ));
        };
        validate_websocket_connection_config(&config)?;
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::WebSocket,
            ConnectionState::Connecting,
        )
        .await;

        let request = handshake_request(&config)?;
        let max_message_size = usize::try_from(config.max_message_bytes).map_err(|_| {
            ProtocolError::InvalidConfiguration("WebSocket message limit is too large".into())
        })?;
        let socket = crate::websocket_security::connect(
            request, &config.security, Duration::from_millis(u64::from(config.timeout_ms)), max_message_size,
        ).await?;

        let cancellation = CancellationToken::new();
        let (outbound, receiver) = mpsc::channel(OUTBOUND_CAPACITY);
        let task = tokio::spawn(run_secured_transport(
            session_id.clone(),
            socket,
            config.security,
            receiver,
            cancellation.clone(),
            events.clone(),
        ));
        self.sessions.insert(
            session_id.clone(),
            WebSocketSession {
                outbound,
                cancellation,
                task: AbortOnDropHandle::new(task),
                max_message_bytes: config.max_message_bytes,
            },
        );
        Ok(())
    }

    async fn disconnect(
        &mut self,
        session_id: &SessionId,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        let Some(session) = self.sessions.remove(session_id) else {
            return Err(ProtocolError::SessionNotFound(
                session_id.as_str().to_string(),
            ));
        };
        try_emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::WebSocket,
            ConnectionState::Disconnecting,
        );
        stop_transport(session).await;
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::WebSocket,
            ConnectionState::Disconnected,
        )
        .await;
        Ok(())
    }

    async fn execute(
        &mut self,
        session_id: &SessionId,
        operation: ProtocolOperation,
        _events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        let session = self
            .sessions
            .get(session_id)
            .ok_or_else(|| ProtocolError::SessionNotFound(session_id.as_str().to_string()))?;
        let ProtocolOperation::WebSocketSend { message } = operation else {
            return Err(ProtocolError::InvalidConfiguration(
                "WebSocket adapter received a non-WebSocket operation".into(),
            ));
        };
        validate_control_message(&message)?;
        if message_size(&message) > session.max_message_bytes {
            return Err(ProtocolError::InvalidConfiguration(format!(
                "WebSocket message exceeded the {}-byte limit",
                session.max_message_bytes
            )));
        }
        let message = protocol_message(message);
        let (acknowledge, response) = oneshot::channel();
        session
            .outbound
            .send(OutboundMessage {
                message,
                acknowledge,
            })
            .await
            .map_err(|_| ProtocolError::Transport("WebSocket connection is closed".into()))?;
        response
            .await
            .map_err(|_| ProtocolError::Transport("WebSocket connection is closed".into()))?
            .map_err(ProtocolError::Transport)
    }

    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError> {
        let sessions = self.sessions.keys().cloned().collect::<Vec<_>>();
        for session_id in sessions {
            self.disconnect(&session_id, events.clone()).await?;
        }
        Ok(())
    }
}

fn validate_websocket_connection_config(
    config: &WebSocketConnectionConfig,
) -> Result<(), ProtocolError> {
    validate_websocket_endpoint(&config.url)?;
    crate::websocket_security::validate(&config.security, &config.url)?;
    if config.timeout_ms == 0 {
        return Err(ProtocolError::InvalidConfiguration(
            "WebSocket timeout must be greater than zero".into(),
        ));
    }
    if !(1..=MAX_CONFIGURED_MESSAGE_BYTES).contains(&config.max_message_bytes) {
        return Err(ProtocolError::InvalidConfiguration(format!(
            "WebSocket message limit must be between 1 byte and {MAX_CONFIGURED_MESSAGE_BYTES} bytes"
        )));
    }
    if config.accept_invalid_certificates || config.accept_invalid_hostnames {
        return Err(ProtocolError::InvalidConfiguration(
            "WebSocket certificate verification cannot be disabled by the native transport".into(),
        ));
    }
    let _ = handshake_request(config)?;
    Ok(())
}

fn handshake_request(
    config: &WebSocketConnectionConfig,
) -> Result<async_tungstenite::tungstenite::http::Request<()>, ProtocolError> {
    let mut request = config
        .url
        .trim()
        .into_client_request()
        .map_err(|error| ProtocolError::InvalidConfiguration(error.to_string()))?;
    for (name, value) in &config.headers {
        let name = HeaderName::from_bytes(name.trim().as_bytes()).map_err(|error| {
            ProtocolError::InvalidConfiguration(format!("Invalid WebSocket header name: {error}"))
        })?;
        if is_reserved_handshake_header(&name) {
            return Err(ProtocolError::InvalidConfiguration(format!(
                "WebSocket header {} is managed by the transport",
                name.as_str()
            )));
        }
        let value = HeaderValue::from_str(value).map_err(|error| {
            ProtocolError::InvalidConfiguration(format!("Invalid WebSocket header value: {error}"))
        })?;
        request.headers_mut().append(name, value);
    }
    if !config.subprotocols.is_empty() {
        let value = config.subprotocols.join(", ");
        let value = HeaderValue::from_str(&value).map_err(|error| {
            ProtocolError::InvalidConfiguration(format!("Invalid WebSocket subprotocol: {error}"))
        })?;
        request
            .headers_mut()
            .insert("Sec-WebSocket-Protocol", value);
    }
    Ok(request)
}

fn is_reserved_handshake_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str().to_ascii_lowercase().as_str(),
        "connection"
            | "host"
            | "upgrade"
            | "sec-websocket-key"
            | "sec-websocket-protocol"
            | "sec-websocket-version"
    )
}

fn validate_control_message(message: &WebSocketMessage) -> Result<(), ProtocolError> {
    match message {
        WebSocketMessage::Ping(bytes) | WebSocketMessage::Pong(bytes) if bytes.len() > 125 => {
            Err(ProtocolError::InvalidConfiguration(
                "WebSocket control payload cannot exceed 125 bytes".into(),
            ))
        }
        WebSocketMessage::Close { reason, .. } if reason.len() > 123 => {
            Err(ProtocolError::InvalidConfiguration(
                "WebSocket close reason cannot exceed 123 bytes".into(),
            ))
        }
        _ => Ok(()),
    }
}

fn message_size(message: &WebSocketMessage) -> u64 {
    let size = match message {
        WebSocketMessage::Text(value) => value.len(),
        WebSocketMessage::Binary(value)
        | WebSocketMessage::Ping(value)
        | WebSocketMessage::Pong(value) => value.len(),
        WebSocketMessage::Close { reason, .. } => reason.len().saturating_add(2),
    };
    u64::try_from(size).unwrap_or(u64::MAX)
}

fn protocol_message(message: WebSocketMessage) -> Message {
    match message {
        WebSocketMessage::Text(value) => Message::Text(value.into()),
        WebSocketMessage::Binary(value) => Message::Binary(value.into()),
        WebSocketMessage::Ping(value) => Message::Ping(value.into()),
        WebSocketMessage::Pong(value) => Message::Pong(value.into()),
        WebSocketMessage::Close { code, reason } => Message::Close(Some(CloseFrame {
            code: CloseCode::from(code),
            reason: reason.into(),
        })),
    }
}

async fn run_secured_transport(
    session_id: SessionId,
    socket: async_tungstenite::WebSocketStream<ConnectStream>,
    security: rustman_protocol_api::HttpSecurityConfig,
    outbound: mpsc::Receiver<OutboundMessage>,
    cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
) {
    // Dropping the transport also closes the peer when output delivery is stalled.
    tokio::select! {
        biased;
        _ = security.credentials_invalidated() => {},
        _ = async {
            emit_connection_state(&events, session_id.clone(), ProtocolKind::WebSocket, ConnectionState::Connected).await;
            run_transport(session_id.clone(), socket, outbound, cancellation.clone(), events.clone()).await;
        } => return,
    }
    let _ = emit_event(&events, &cancellation, ProtocolEvent::Error {
        session_id: Some(session_id.clone()), kind: Some(ProtocolKind::WebSocket),
        message: "Session credentials expired, changed or cleared; authorize and reconnect".into(),
        affects_connection: true, will_retry: false,
    }).await;
    emit_connection_state(&events, session_id, ProtocolKind::WebSocket, ConnectionState::Disconnected).await;
}

async fn run_transport(
    session_id: SessionId,
    mut socket: async_tungstenite::WebSocketStream<ConnectStream>,
    mut outbound: mpsc::Receiver<OutboundMessage>,
    cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
) {
    loop {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                let _ = socket.close(None).await;
                break;
            }
            outgoing = outbound.recv() => {
                let Some(outgoing) = outgoing else {
                    let _ = socket.close(None).await;
                    break;
                };
                let closes = outgoing.message.is_close();
                let result = socket.send(outgoing.message).await.map_err(|error| error.to_string());
                let failed = result.is_err();
                let _ = outgoing.acknowledge.send(result);
                if closes || failed {
                    break;
                }
            }
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(message)) => {
                        let closes = message.is_close();
                        let (destination, payload) = received_message(message);
                        if emit_event(
                            &events,
                            &cancellation,
                            ProtocolEvent::MessageReceived {
                                session_id: session_id.clone(),
                                kind: ProtocolKind::WebSocket,
                                destination,
                                payload,
                            },
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                        if closes {
                            break;
                        }
                    }
                    Some(Err(error)) => {
                        let _ = emit_event(
                            &events,
                            &cancellation,
                            ProtocolEvent::Error {
                                session_id: Some(session_id.clone()),
                                kind: Some(ProtocolKind::WebSocket),
                                message: crate::websocket_security::error_message(error),
                                affects_connection: true,
                                will_retry: false,
                            },
                        )
                        .await;
                        break;
                    }
                    None => {
                        break;
                    }
                }
            }
        }
    }
    // Outbound Close also ends transport ownership; every exit must update clients.
    emit_connection_state(
        &events,
        session_id,
        ProtocolKind::WebSocket,
        ConnectionState::Disconnected,
    )
    .await;
}

fn received_message(message: Message) -> (String, Vec<u8>) {
    match message {
        Message::Text(value) => ("text".into(), value.as_bytes().to_vec()),
        Message::Binary(value) => ("binary".into(), value.to_vec()),
        Message::Ping(value) => ("ping".into(), value.to_vec()),
        Message::Pong(value) => ("pong".into(), value.to_vec()),
        Message::Close(frame) => {
            let payload = frame.map_or_else(Vec::new, |frame| {
                serde_json::to_vec(&serde_json::json!({
                    "code": u16::from(frame.code),
                    "reason": frame.reason.as_str(),
                }))
                .unwrap_or_default()
            });
            ("close".into(), payload)
        }
        Message::Frame(frame) => ("frame".into(), frame.into_payload().to_vec()),
    }
}

async fn emit_event(
    events: &mpsc::Sender<ProtocolEvent>,
    cancellation: &CancellationToken,
    event: ProtocolEvent,
) -> Result<(), ()> {
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(()),
        result = events.send(event) => result.map_err(|_| ()),
    }
}

async fn stop_transport(session: WebSocketSession) {
    const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_millis(500);

    session.cancellation.cancel();
    let mut task = session.task;
    if tokio::time::timeout(GRACEFUL_STOP_TIMEOUT, &mut task)
        .await
        .is_err()
    {
        task.abort();
        let _ = task.await;
    }
}
