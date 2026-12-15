//! One isolated, finite echo scenario over the existing protocol ports.
use super::{HttpRunnerExecutor, RunProtocol, RunRequest, StepCompletion, StepStatus};
use crate::environment::TemplateContext;
use rustman_domain::request::{WebSocketDefinition, WebSocketPayload};
use rustman_protocol_api::*;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
pub const MAX_EVENTS: usize = 256;

pub struct WebSocketScenarioSession {
    pub commands: Arc<dyn ProtocolCommandPort>,
    pub events: Box<dyn ProtocolEventSource>,
}
pub trait WebSocketScenarioTransport: Send + Sync {
    fn open(&self) -> WebSocketScenarioSession;
}

pub struct WebSocketRunner {
    transport: Arc<dyn WebSocketScenarioTransport>,
    active: Mutex<Option<Arc<dyn ProtocolCommandPort>>>,
}
impl WebSocketRunner {
    pub fn new(transport: Arc<dyn WebSocketScenarioTransport>) -> Self {
        Self {
            transport,
            active: Mutex::new(None),
        }
    }

    pub async fn finish_step(&self) -> Result<(), &'static str> {
        let commands = self
            .active
            .lock()
            .map_err(|_| "WebSocket cleanup state unavailable")?
            .clone();
        if let Some(commands) = commands {
            match tokio::time::timeout(std::time::Duration::from_secs(5), commands.shutdown()).await
            {
                Ok(Ok(())) => {
                    self.active
                        .lock()
                        .map_err(|_| "WebSocket cleanup state unavailable")?
                        .take();
                }
                _ => return Err("WebSocket shutdown was not acknowledged; run stopped"),
            }
        }
        Ok(())
    }

    pub(super) async fn execute(
        &self,
        request: &RunRequest,
        context: TemplateContext,
        http: &HttpRunnerExecutor,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        let mut result =
            StepCompletion::failed(RunProtocol::WebSocket, "WebSocket preparation failed");
        if super::preflight::validate_rules(RunProtocol::WebSocket, &request.rules).is_err() {
            result.detail = "WebSocket scenario requires an explicit echo assertion";
            return result;
        }
        let Ok(prepared) = crate::preparation::prepare_request_with_options(
            &request.definition,
            context,
            http.artifacts.as_ref(),
            &http.preparation,
        )
        .await
        else {
            return result;
        };
        let (ProtocolConfig::WebSocket(mut config), ProtocolOperation::WebSocketSend { message }) =
            (prepared.config, prepared.operation)
        else {
            return result;
        };
        let (expected_kind, expected) = match &message {
            WebSocketMessage::Text(text) => ("text", text.as_bytes()),
            WebSocketMessage::Binary(bytes) => ("binary", bytes.as_slice()),
            _ => return result,
        };
        if expected.len() > MAX_FRAME_BYTES {
            result.detail = "WebSocket frame exceeds 1 MiB";
            return result;
        }
        config.max_message_bytes = MAX_FRAME_BYTES as u64;
        let security = config.security.clone();
        if security.validate_credentials().is_err() {
            return result;
        }
        let WebSocketScenarioSession {
            commands,
            mut events,
        } = {
            let Ok(mut active) = self.active.lock() else {
                return result;
            };
            if active.is_some() {
                result.detail = "Previous WebSocket step has not been closed";
                return result;
            }
            let session = self.transport.open();
            // Retain commands across a canceled/dropped execute future for acknowledged cleanup.
            *active = Some(session.commands.clone());
            session
        };
        let session_id = SessionId::new("runner-websocket").expect("static session ID");
        let execution_id = ExecutionId::new();
        if commands
            .send(ProtocolCommand::Connect {
                session_id: session_id.clone(),
                config: ProtocolConfig::WebSocket(config),
            })
            .is_err()
        {
            result.detail = "WebSocket connection could not start";
            return result;
        }
        let mut sent = false;
        let mut acknowledged = false;
        let mut matched = false;
        let mut received_bytes = 0usize;
        for _ in 0..MAX_EVENTS {
            let event = tokio::select! {
                biased;
                () = cancellation.cancelled() => {
                    result.status = StepStatus::Canceled;
                    result.detail = "WebSocket scenario canceled";
                    return result;
                }
                () = security.credentials_invalidated() => {
                    result.detail = "WebSocket credentials expired or changed";
                    return result;
                }
                event = events.recv() => event,
            };
            match event.map(ProtocolEvent::into_payload) {
                Some(ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                }) if !sent => {
                    if commands
                        .send(ProtocolCommand::Execute {
                            session_id: session_id.clone(),
                            execution_id,
                            operation: ProtocolOperation::WebSocketSend {
                                message: message.clone(),
                            },
                        })
                        .is_err()
                    {
                        result.detail = "WebSocket frame could not be sent";
                        return result;
                    }
                    sent = true;
                }
                Some(ProtocolEvent::MessageReceived {
                    destination,
                    payload,
                    ..
                }) => {
                    received_bytes = received_bytes.saturating_add(payload.len());
                    if received_bytes > MAX_FRAME_BYTES {
                        result.detail = "WebSocket received payload budget exceeded";
                        return result;
                    }
                    matched |= sent && destination == expected_kind && payload == expected;
                }
                Some(ProtocolEvent::ExecutionFinished {
                    outcome: ExecutionOutcome::Completed,
                    execution_id: id,
                    ..
                }) if id == execution_id => acknowledged = true,
                Some(ProtocolEvent::ExecutionFinished {
                    outcome: ExecutionOutcome::Failed(_) | ExecutionOutcome::Canceled,
                    ..
                })
                | Some(ProtocolEvent::Error { .. }) => {
                    result.detail = "WebSocket handshake or frame transport failed";
                    return result;
                }
                None
                | Some(ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Disconnected,
                    ..
                }) => {
                    result.detail = "WebSocket closed before a matching frame";
                    return result;
                }
                _ => {}
            }
            if matched && acknowledged {
                result.status = StepStatus::Passed;
                result.detail = "WebSocket echo matched";
                super::rules::apply_bytes(
                    &mut result,
                    expected,
                    &request.rules,
                );
                return result;
            }
        }
        result.detail = "WebSocket event budget exceeded";
        result
    }
}

pub(super) fn request_support(input: &WebSocketDefinition) -> Result<(), &'static str> {
    if input.url.trim().is_empty() {
        return Err("Save a WebSocket endpoint first");
    }
    if [&input.scripts.before, &input.scripts.after]
        .into_iter()
        .any(|s| s.as_ref().is_some_and(|s| !s.trim().is_empty()))
    {
        return Err("WebSocket Runner scripts are not supported");
    }
    let len = match &input.payload {
        WebSocketPayload::Text { content } => content.len(),
        WebSocketPayload::Binary { bytes } => bytes.len(),
        _ => return Err("WebSocket Runner supports text or binary echo frames only"),
    };
    if len > MAX_FRAME_BYTES {
        return Err("WebSocket frame exceeds 1 MiB");
    }
    Ok(())
}
