mod security;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use sioc::client::{ClientBuilder, Emit, SocketSender};
use sioc::error::PayloadError;
use sioc::marker::{HasAck, NoAck, HasBinary};
use sioc::packet::{Directive, DynAck, DynEvent, Signal};
use sioc::prelude::TransportStrategy;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;
use url::Url;

use super::state_events::{emit_connection_state, try_emit_connection_state};
use rustman_protocol_api::endpoint::parse_network_endpoint;
use rustman_protocol_api::ProtocolAdapter;
use rustman_protocol_api::{
    ConnectionState, ProtocolConfig, ProtocolError, ProtocolEvent, ProtocolKind, ProtocolOperation,
    SessionId, SocketIoConnectionConfig,
};

struct SocketIoSession {
    sender: Arc<Mutex<Option<SocketSender>>>,
    cancellation: CancellationToken,
    connect_task: AbortOnDropHandle<()>,
}

#[derive(Default)]
pub struct SocketIoAdapter {
    no_reconnect: bool,
    sessions: HashMap<SessionId, SocketIoSession>,
}

impl SocketIoAdapter {
    pub fn without_reconnect()->Self {Self {no_reconnect:true, ..Self::default()}}
}
#[async_trait]
impl ProtocolAdapter for SocketIoAdapter {
    fn kind(&self) -> ProtocolKind {
        ProtocolKind::SocketIo
    }

    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        let ProtocolConfig::SocketIo(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "Adapter configuration mismatch".into(),
            ));
        };
        validate_socketio_connection_config(config)
    }

    async fn connect(
        &mut self,
        session_id: SessionId,
        config: ProtocolConfig,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        crate::install_tls_provider();
        let has_active_session = match self.sessions.get(&session_id) {
            Some(session) if !session.connect_task.is_finished() && !session.cancellation.is_cancelled() => true,
            Some(_) => false,
            None => false,
        };
        if has_active_session {
            return Err(ProtocolError::SessionAlreadyExists(
                session_id.as_str().to_string(),
            ));
        }
        if let Some(stale_session) = self.sessions.remove(&session_id) {
            stale_session.connect_task.abort();
            let _ = stale_session.connect_task.await;
        }
        let ProtocolConfig::SocketIo(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "Socket.IO adapter received a non-Socket.IO configuration".to_string(),
            ));
        };
        validate_socketio_connection_config(&config)?;
        let target = socketio_connection_target(&config)?;
        let headers = socketio_headers(&config.headers)?;
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::SocketIo,
            ConnectionState::Connecting,
        )
        .await;

        let cancellation = CancellationToken::new();
        let sender = Arc::new(Mutex::new(None));
        let connect_task = tokio::spawn(run_socketio_connect(
            session_id.clone(),
            target,
            SocketIoHandshake { no_reconnect:self.no_reconnect, headers, auth: config.auth, security: config.security },
            sender.clone(),
            cancellation.clone(),
            events,
        ));
        self.sessions.insert(
            session_id,
            SocketIoSession {
                sender,
                cancellation,
                connect_task: AbortOnDropHandle::new(connect_task),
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
            ProtocolKind::SocketIo,
            ConnectionState::Disconnecting,
        );
        stop_socketio_session(session).await?;
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::SocketIo,
            ConnectionState::Disconnected,
        )
        .await;
        Ok(())
    }

    async fn execute(
        &mut self,
        session_id: &SessionId,
        operation: ProtocolOperation,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        let Some(session) = self.sessions.get(session_id) else {
            return Err(ProtocolError::SessionNotFound(
                session_id.as_str().to_string(),
            ));
        };
        let (event, payload, ack_timeout, attachments) = match operation {
            ProtocolOperation::SocketIoEmit { event, payload } => (event, payload, None, Vec::new()),
            ProtocolOperation::SocketIoEmitWithAck {
                event,
                payload,
                timeout_ms,
            } => {
                if !(1..=30_000).contains(&timeout_ms) {
                    return Err(ProtocolError::InvalidConfiguration(
                        "Socket.IO acknowledgement timeout must be 1-30000 ms".into(),
                    ));
                }
                (event, payload, Some(Duration::from_millis(timeout_ms)), Vec::new())
            }
            ProtocolOperation::SocketIoEmitBinary { event, payload, attachments, ack_timeout_ms } => {
                if attachments.is_empty() || attachments.len() > 8
                    || attachments.iter().try_fold(0usize, |sum, bytes| sum.checked_add(bytes.len()))
                        .is_none_or(|sum| sum > 256 * 1024)
                    || ack_timeout_ms.is_some_and(|ms| !(1..=30_000).contains(&ms)) {
                    return Err(ProtocolError::InvalidConfiguration("Invalid Socket.IO attachment count, size or acknowledgement timeout".into()));
                }
                (event, payload, ack_timeout_ms.map(Duration::from_millis), attachments)
            }
            _ => {
                return Err(ProtocolError::InvalidConfiguration(
                    "Socket.IO adapter received a non-Socket.IO operation".to_string(),
                ))
            }
        };
        if event.trim().is_empty() {
            return Err(ProtocolError::InvalidConfiguration(
                "Socket.IO event name cannot be empty".to_string(),
            ));
        }
        let Some(sender) = session.sender.lock().await.clone() else {
            return Err(ProtocolError::InvalidConfiguration(
                "Socket.IO connection is not ready".to_string(),
            ));
        };
        let dynamic = if attachments.is_empty() {
            DynamicSocketIoEvent::new(event.trim(), payload)?
        } else { DynamicSocketIoEvent::with_attachments(event.trim(), payload, attachments)? };
        if let Some(timeout) = ack_timeout {
            let mut cleanup = PendingAckCleanup(Some(sender.clone()));
            let acknowledgement = sender
                .emit(DynamicSocketIoAckEvent(dynamic))
                .await
                .map_err(|error| ProtocolError::Transport(error.to_string()))?;
            let ack = tokio::time::timeout(timeout, acknowledgement)
                .await
                .map_err(|_| {
                    ProtocolError::Transport("Socket.IO acknowledgement timed out; delivery is unknown, no automatic replay".into())
                })?
                .map_err(|error| ProtocolError::Transport(error.to_string()))?;
            cleanup.0.take();
            let _ = events
                .send(ProtocolEvent::SocketIoMessageReceived {
                    session_id: session_id.clone(),
                    kind: ProtocolKind::SocketIo,
                    destination: format!("{} (ack)", event.trim()),
                    payload: ack.payload.as_bytes().to_vec(),
                    original_json: ack.payload.as_bytes().to_vec(),
                    attachments: ack.attachments.unwrap_or_default().into_iter().map(|bytes| bytes.to_vec()).collect(),
                })
                .await;
        } else {
            sender
                .emit(dynamic)
                .await
                .map_err(|error| ProtocolError::Transport(error.to_string()))?;
        }
        let _ = events
            .send(ProtocolEvent::OperationCompleted {
                session_id: session_id.clone(),
                kind: ProtocolKind::SocketIo,
                description: format!(
                    "Socket.IO event {}: {}",
                    if ack_timeout.is_some() {
                        "acknowledged"
                    } else {
                        "accepted by the transport (peer acknowledgement not requested)"
                    },
                    event.trim()
                ),
            })
            .await;
        Ok(())
    }

    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError> {
        let session_ids: Vec<_> = self.sessions.keys().cloned().collect();
        for session_id in session_ids {
            self.disconnect(&session_id, events.clone()).await?;
        }
        Ok(())
    }
}

struct SocketIoHandshake {
    no_reconnect: bool,
    headers: Vec<(HeaderName, HeaderValue)>,
    auth: Option<serde_json::Value>,
    security: rustman_protocol_api::HttpSecurityConfig,
}

async fn run_socketio_connect(
    session_id: SessionId, target: SocketIoConnectionTarget, handshake: SocketIoHandshake,
    sender_slot: Arc<Mutex<Option<SocketSender>>>, cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
) {
    let security = handshake.security.clone();
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => None,
        _ = security.credentials_invalidated() => Some(security::REVOKED),
        result = run_socketio_loop(session_id.clone(), target, handshake, sender_slot.clone(), cancellation.clone(), events.clone()) => result,
    };
    sender_slot.lock().await.take();
    cancellation.cancel();
    if let Some(message) = result {
        emit_socketio_error(&events, &session_id, message.into(), false).await;
    }
    emit_connection_state(&events, session_id, ProtocolKind::SocketIo, ConnectionState::Disconnected).await;
}

async fn run_socketio_loop(
    session_id: SessionId,
    target: SocketIoConnectionTarget,
    handshake: SocketIoHandshake,
    sender_slot: Arc<Mutex<Option<SocketSender>>>,
    cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
) -> Option<&'static str> {
    let endpoint = match Url::parse(&target.endpoint) {
        Ok(endpoint) => endpoint,
        Err(_) => return Some("Invalid Socket.IO endpoint"),
    };
    let namespace = target.namespace.unwrap_or_else(|| "/".to_string());
    let auth = handshake.auth.map_or_else(String::new, |value| value.to_string());
    let secure_connector = security::SecureConnector::new(handshake.security);
    let mut first_attempt = true;

    loop {
        if cancellation.is_cancelled() {
            return None;
        }
        if !first_attempt {
            if handshake.no_reconnect {return Some("Socket.IO connection ended; no retry performed");}
            emit_connection_state(
                &events,
                session_id.clone(),
                ProtocolKind::SocketIo,
                ConnectionState::Reconnecting,
            )
            .await;
            tokio::select! {
                _ = cancellation.cancelled() => return None,
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
        }
        first_attempt = false;

        let connector_headers = handshake.headers.clone();
        let connector_state = secure_connector.clone();
        let connector = move |url: Url| {
            let state = connector_state.clone(); let headers = connector_headers.clone();
            async move { state.connect(url, headers).await }
        };
        let client = match ClientBuilder::new(endpoint.clone())
            .path("")
            .transport(TransportStrategy::WebSocket)
            .websocket_connector(connector)
            .open()
        {
            Ok(client) => client,
            Err(_) => return Some("Invalid Socket.IO connection configuration"),
        };
        let (sender, mut receiver) =
            match client.connect_with(namespace.clone(), auth.clone()).await {
                Ok(socket) => socket,
                Err(_) => {
                    if handshake.no_reconnect {return Some("Socket.IO connection failed; no retry performed");}
                    if let Some((message, false)) = secure_connector.failure() { return Some(message); }
                    emit_socketio_error(&events, &session_id, "Socket.IO connection interrupted; reconnecting".into(), true).await;
                    continue;
                }
            };
        let mut connected = false;
        let connect_timeout = tokio::time::sleep(Duration::from_secs(15));
        tokio::pin!(connect_timeout);
        loop {
            let signal = tokio::select! {
                _ = cancellation.cancelled() => {
                    sender.disconnect().await;
                    *sender_slot.lock().await = None;
                    return None;
                }
                _ = &mut connect_timeout, if !connected => {
                    emit_socketio_error(
                        &events,
                        &session_id,
                        "Socket.IO connection timed out".to_string(),
                        true,
                    ).await;
                    None
                }
                signal = receiver.recv() => signal,
            };
            match signal {
                Some(Signal::Connect(_)) => {
                    if !connected {
                        connected = true;
                        *sender_slot.lock().await = Some(sender.clone());
                        emit_connection_state(
                            &events,
                            session_id.clone(),
                            ProtocolKind::SocketIo,
                            ConnectionState::Connected,
                        )
                        .await;
                    }
                }
                Some(Signal::Event(event)) => {
                    let original_json = event.payload.as_bytes().to_vec();
                    let attachments = event.attachments.as_ref().into_iter().flatten().map(|bytes| bytes.to_vec()).collect();
                    let (destination, payload) = socketio_received_payload(event);
                    let _ = events
                        .send(ProtocolEvent::SocketIoMessageReceived {
                            session_id: session_id.clone(),
                            kind: ProtocolKind::SocketIo,
                            destination,
                            payload,
                            original_json,
                            attachments,
                        })
                        .await;
                }
                Some(Signal::ConnectError(_)) => return Some("Socket.IO namespace authentication rejected; check namespace credentials and reconnect"),
                Some(Signal::Disconnect) | None => break,
            }
        }
        *sender_slot.lock().await = None;
        if let Some((message, retry)) = secure_connector.failure() {
            if !retry { return Some(message); }
            emit_socketio_error(&events, &session_id, message.into(), true).await;
        }
        // A closed peer cannot acknowledge namespace cleanup. Do not stall reconnect.
        let _ = tokio::time::timeout(Duration::from_millis(250), sender.disconnect()).await;
    }
}

async fn emit_socketio_error(
    events: &mpsc::Sender<ProtocolEvent>,
    session_id: &SessionId,
    message: String,
    will_retry: bool,
) {
    let _ = events
        .send(ProtocolEvent::Error {
            session_id: Some(session_id.clone()),
            kind: Some(ProtocolKind::SocketIo),
            message,
            affects_connection: true,
            will_retry,
        })
        .await;
}

async fn stop_socketio_session(session: SocketIoSession) -> Result<(), ProtocolError> {
    const TASK_STOP_TIMEOUT: Duration = Duration::from_millis(250);
    const CLIENT_DISCONNECT_TIMEOUT: Duration = Duration::from_secs(2);

    session.cancellation.cancel();
    let mut connect_task = session.connect_task;
    if tokio::time::timeout(TASK_STOP_TIMEOUT, &mut connect_task)
        .await
        .is_err()
    {
        connect_task.abort();
        let _ = connect_task.await;
    }

    let Some(sender) = session.sender.lock().await.take() else {
        return Ok(());
    };
    tokio::time::timeout(CLIENT_DISCONNECT_TIMEOUT, sender.disconnect())
        .await
        .map_err(|_| ProtocolError::Transport("Socket.IO disconnect timed out".to_string()))?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct SocketIoConnectionTarget {
    endpoint: String,
    namespace: Option<String>,
}

fn socketio_connection_target(
    config: &SocketIoConnectionConfig,
) -> Result<SocketIoConnectionTarget, ProtocolError> {
    let mut url =
        parse_network_endpoint("Socket.IO", &config.url, &["http", "https", "ws", "wss"])?;
    let namespace = match url.path().trim_matches('/') {
        "" => None,
        path => Some(format!("/{path}")),
    };
    let configured_path = config.path.trim().trim_matches('/');
    let path = if configured_path.is_empty() {
        "socket.io"
    } else {
        configured_path
    };
    url.set_path(&format!("/{path}/"));
    Ok(SocketIoConnectionTarget {
        endpoint: url.to_string(),
        namespace,
    })
}

pub(crate) fn validate_socketio_connection_config(
    config: &SocketIoConnectionConfig,
) -> Result<(), ProtocolError> {
    socketio_connection_target(config)?;
    security::validate(&config.security, &config.url)?;
    if config.auth.as_ref().is_some_and(|auth| !auth.is_object() || auth.to_string().len() > 16384) {
        return Err(ProtocolError::InvalidConfiguration("Socket.IO namespace auth must be a JSON object of at most 16384 bytes".into()));
    }
    socketio_headers(&config.headers)?;
    Ok(())
}

fn socketio_headers(
    headers: &[(String, String)],
) -> Result<Vec<(HeaderName, HeaderValue)>, ProtocolError> {
    headers
        .iter()
        .map(|(name, value)| {
            let name = HeaderName::try_from(name.as_str()).map_err(|error| {
                ProtocolError::InvalidConfiguration(format!(
                    "Invalid Socket.IO header name: {error}"
                ))
            })?;
            let value = HeaderValue::try_from(value.as_str()).map_err(|error| {
                ProtocolError::InvalidConfiguration(format!(
                    "Invalid Socket.IO header value: {error}"
                ))
            })?;
            Ok((name, value))
        })
        .collect()
}

struct DynamicSocketIoEvent {
    payload: String,
    binary: Option<sioc::binary::AttachmentsBuilder>,
}

impl DynamicSocketIoEvent {
    fn new(event: &str, payload: serde_json::Value) -> Result<Self, ProtocolError> {
        let payload = serde_json::to_string(&serde_json::json!([event, payload]))
            .map_err(|error| ProtocolError::InvalidConfiguration(error.to_string()))?;
        Ok(Self { payload, binary: None })
    }
    fn with_attachments(event: &str, payload: serde_json::Value, attachments: Vec<Vec<u8>>) -> Result<Self, ProtocolError> {
        let mut builder = sioc::binary::AttachmentsBuilder::new();
        let slots: Vec<_> = attachments.into_iter().map(|bytes| builder.attach(bytes.into())).collect();
        // The upstream builder owns binary placeholders and transport framing.
        // Rustman exposes metadata as argument 1 and an attachment array as argument 2.
        let payload = serde_json::to_string(&serde_json::json!([event, payload, slots]))
            .map_err(|error| ProtocolError::InvalidConfiguration(error.to_string()))?;
        Ok(Self { payload, binary: Some(builder) })
    }
}

impl Emit<NoAck, HasBinary> for DynamicSocketIoEvent {
    type Output = ();

    fn prepare(self) -> Result<(Directive, Self::Output), PayloadError> {
        Ok((
            Directive::Event {
                payload: self.payload.into(),
                tx: None,
                attachments: self.binary.map(|builder| builder.finish()),
            },
            (),
        ))
    }
}

struct DynamicSocketIoAckEvent(DynamicSocketIoEvent);

struct PendingAckCleanup(Option<SocketSender>);

impl Drop for PendingAckCleanup {
    fn drop(&mut self) {
        let Some(sender) = self.0.take() else { return };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        // sioc retains pending acknowledgements until reply or namespace removal. An
        // abandoned wait must release that namespace; the session loop reconnects it.
        runtime.spawn(async move {
            let _ = tokio::time::timeout(Duration::from_millis(250), sender.disconnect()).await;
        });
    }
}

// sioc owns acknowledgement IDs, routing and transport. Keep arbitrary JSON arguments
// instead of imposing a fixed typed acknowledgement schema on an API inspection client.
impl Emit<HasAck<()>, HasBinary> for DynamicSocketIoAckEvent {
    type Output = oneshot::Receiver<DynAck>;

    fn prepare(self) -> Result<(Directive, Self::Output), PayloadError> {
        let (tx, rx) = oneshot::channel();
        Ok((
            Directive::Event {
                payload: self.0.payload.into(),
                tx: Some(tx),
                attachments: self.0.binary.map(|builder| builder.finish()),
            },
            rx,
        ))
    }
}

fn socketio_received_payload(event: DynEvent) -> (String, Vec<u8>) {
    let Ok(serde_json::Value::Array(values)) = serde_json::from_str(&event.payload) else {
        return ("message".to_string(), event.payload.as_bytes().to_vec());
    };
    let destination = values
        .first()
        .and_then(serde_json::Value::as_str)
        .unwrap_or("message")
        .to_string();
    let payload = if values.first().is_some_and(serde_json::Value::is_string) {
        &values[1..]
    } else {
        values.as_slice()
    };
    (
        destination,
        serde_json::to_vec(payload).unwrap_or_else(|_| b"[]".to_vec()),
    )
}
