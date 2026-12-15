use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::Stream;
use reqwest_eventsource::retry::Constant;
use reqwest_eventsource::{Event, EventSource};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use super::state_events::{emit_connection_state, try_emit_connection_state};
use rustman_protocol_api::endpoint::parse_network_endpoint;
use rustman_protocol_api::ProtocolAdapter;
use rustman_protocol_api::{
    ConnectionState, ProtocolConfig, ProtocolError, ProtocolEvent, ProtocolKind, ProtocolOperation,
    SessionId, SseConnectionConfig,
};

const SSE_RECONNECT_DELAY: Duration = Duration::from_secs(3);

struct SseSession {
    cancellation: CancellationToken,
    event_task: AbortOnDropHandle<()>,
}

#[derive(Default)]
pub struct SseAdapter {
    no_reconnect: bool,
    sessions: HashMap<SessionId, SseSession>,
}

impl SseAdapter {
    pub fn without_reconnect() -> Self { Self {no_reconnect:true, ..Self::default()} }
    async fn clear_terminal_session(
        &mut self,
        session_id: &SessionId,
    ) -> Result<(), ProtocolError> {
        if self
            .sessions
            .get(session_id)
            .is_some_and(|session| !session.event_task.is_finished())
        {
            return Err(ProtocolError::SessionAlreadyExists(
                session_id.as_str().to_string(),
            ));
        }
        if let Some(stale_session) = self.sessions.remove(session_id) {
            let _ = stale_session.event_task.await;
        }
        Ok(())
    }
}

#[async_trait]
impl ProtocolAdapter for SseAdapter {
    fn kind(&self) -> ProtocolKind {
        ProtocolKind::Sse
    }

    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        let ProtocolConfig::Sse(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "Adapter configuration mismatch".into(),
            ));
        };
        validate_sse_connection_config(config)
    }

    async fn connect(
        &mut self,
        session_id: SessionId,
        config: ProtocolConfig,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        crate::install_tls_provider();
        self.clear_terminal_session(&session_id).await?;

        let ProtocolConfig::Sse(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "SSE adapter received a non-SSE configuration".to_string(),
            ));
        };
        validate_sse_connection_config(&config)?;

        let client = crate::http_security::client_builder(&config.security, &config.url)?
            .connect_timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| {
                ProtocolError::Transport(crate::diagnostics::http_error_message(error))
            })?;
        let mut event_source = EventSource::new(
            client
                .get(config.url.trim())
                .headers(crate::headers::header_map(&config.headers)?),
        )
        .map_err(|error| ProtocolError::Transport(error.to_string()))?;
        if self.no_reconnect {
            event_source.set_retry_policy(Box::new(reqwest_eventsource::retry::Never));
        } else { event_source.set_retry_policy(Box::new(sse_retry_policy())); }
        let cancellation = CancellationToken::new();
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Sse,
            ConnectionState::Connecting,
        )
        .await;
        let event_task = tokio::spawn(run_event_stream(
            self.no_reconnect,
            session_id.clone(),
            config.event_type,
            config.security,
            event_source,
            cancellation.clone(),
            events,
        ));

        self.sessions.insert(
            session_id,
            SseSession {
                cancellation,
                event_task: AbortOnDropHandle::new(event_task),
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
            ProtocolKind::Sse,
            ConnectionState::Disconnecting,
        );
        stop_event_task(session).await;
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Sse,
            ConnectionState::Disconnected,
        )
        .await;
        Ok(())
    }

    async fn execute(
        &mut self,
        _session_id: &SessionId,
        _operation: ProtocolOperation,
        _events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        Err(ProtocolError::InvalidConfiguration(
            "SSE connections do not support outbound operations".to_string(),
        ))
    }

    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError> {
        let session_ids: Vec<_> = self.sessions.keys().cloned().collect();
        for session_id in session_ids {
            self.disconnect(&session_id, events.clone()).await?;
        }
        Ok(())
    }
}

fn sse_retry_policy() -> Constant {
    Constant::new(SSE_RECONNECT_DELAY, None)
}

async fn stop_event_task(session: SseSession) {
    const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_millis(250);

    session.cancellation.cancel();
    let mut event_task = session.event_task;
    if tokio::time::timeout(GRACEFUL_STOP_TIMEOUT, &mut event_task)
        .await
        .is_err()
    {
        event_task.abort();
        let _ = event_task.await;
    }
}

pub(crate) fn validate_sse_connection_config(
    config: &SseConnectionConfig,
) -> Result<(), ProtocolError> {
    config.security.validate_credentials()?;
    parse_network_endpoint("SSE", &config.url, &["http", "https"])?;
    crate::headers::header_map(&config.headers)?;
    Ok(())
}

async fn run_event_stream(
    no_reconnect: bool,
    session_id: SessionId,
    event_type: String,
    security: rustman_protocol_api::HttpSecurityConfig,
    event_source: EventSource,
    cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
) {
    // The losing future owns the response, so dropping it closes idle or stalled
    // streams before terminal event delivery can wait on a slow consumer.
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => return,
        _ = security.credentials_invalidated() => {},
        _ = run_event_stream_loop(no_reconnect, session_id.clone(), event_type, security.clone(), event_source, cancellation.clone(), events.clone()) => return,
    }
    let _ = events.send(ProtocolEvent::Error {
        session_id: Some(session_id.clone()), kind: Some(ProtocolKind::Sse),
        message: "Session credentials expired, changed or cleared; authorize and reconnect".into(),
        affects_connection: true, will_retry: false,
    }).await;
    emit_connection_state(&events, session_id, ProtocolKind::Sse, ConnectionState::Disconnected).await;
}

async fn run_event_stream_loop(
    no_reconnect: bool,
    session_id: SessionId,
    event_type: String,
    security: rustman_protocol_api::HttpSecurityConfig,
    mut event_source: EventSource,
    cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
) {
    loop {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                event_source.close();
                break;
            }
            // EventSource owns parsing, Last-Event-ID and retry timing. Check before
            // every poll, including the poll that initiates a delayed reconnect.
            event = std::future::poll_fn(|cx| {
                if let Err(error) = security.validate_credentials() {
                    return std::task::Poll::Ready(Err(error));
                }
                std::pin::Pin::new(&mut event_source).poll_next(cx).map(Ok)
            }) => {
                let event = match event {
                    Ok(event) => event,
                    Err(error) => {
                        event_source.close();
                        let _ = events.send(ProtocolEvent::Error {
                            session_id: Some(session_id.clone()), kind: Some(ProtocolKind::Sse),
                            message: error.user_message(), affects_connection: true, will_retry: false,
                        }).await;
                        emit_connection_state(&events, session_id.clone(), ProtocolKind::Sse, ConnectionState::Disconnected).await;
                        break;
                    }
                };
                match event {
                    Some(Ok(Event::Open)) => {
                        emit_connection_state(
                            &events,
                            session_id.clone(),
                            ProtocolKind::Sse,
                            ConnectionState::Connected,
                        )
                        .await;
                    }
                    Some(Ok(Event::Message(message))) => {
                        if event_type_matches(&event_type, &message.event) {
                            let destination = if message.event.is_empty() {
                                "message".to_string()
                            } else {
                                message.event
                            };
                            let _ = events
                                .send(ProtocolEvent::MessageReceived {
                                    session_id: session_id.clone(),
                                    kind: ProtocolKind::Sse,
                                    destination,
                                    payload: message.data.into_bytes(),
                                })
                                .await;
                        }
                    }
                    Some(Err(error)) => {
                        let terminal = no_reconnect || matches!(&error, reqwest_eventsource::Error::InvalidStatusCode(status, _) if status.is_client_error());
                        let _ = events
                            .send(ProtocolEvent::Error {
                                session_id: Some(session_id.clone()),
                                kind: Some(ProtocolKind::Sse),
                                message: sse_error_message(error),
                                affects_connection: true,
                                will_retry: !terminal,
                            })
                            .await;
                        emit_connection_state(
                            &events,
                            session_id.clone(),
                            ProtocolKind::Sse,
                            if terminal { ConnectionState::Disconnected } else { ConnectionState::Reconnecting },
                        )
                        .await;
                        if terminal {
                            event_source.close();
                            break;
                        }
                    }
                    None => {
                        emit_connection_state(
                            &events,
                            session_id.clone(),
                            ProtocolKind::Sse,
                            ConnectionState::Disconnected,
                        )
                        .await;
                        break;
                    }
                }
            }
        }
    }
}

fn event_type_matches(filter: &str, incoming: &str) -> bool {
    let filter = filter.trim();
    filter.is_empty() || filter == incoming || (filter == "message" && incoming.is_empty())
}

fn sse_error_message(error: reqwest_eventsource::Error) -> String {
    use reqwest_eventsource::Error;
    match error {
        Error::Transport(error) => crate::diagnostics::http_error_message(error),
        Error::InvalidStatusCode(status, _) => format!("SSE server returned HTTP {status}"),
        Error::InvalidContentType(_, _) => "SSE server must return text/event-stream".into(),
        Error::Utf8(_) | Error::Parser(_) => "SSE server returned an invalid event stream".into(),
        Error::InvalidLastEventId(_) => "SSE server returned an invalid event ID".into(),
        Error::StreamEnded => "SSE stream ended".into(),
    }
}
