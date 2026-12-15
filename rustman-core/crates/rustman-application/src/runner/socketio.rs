//! Finite Socket.IO ACK or correlated-event exchanges over the shared adapter port.
use super::{
    scenario::streams::StreamSession, HttpRunnerExecutor, RunProtocol, RunRequest, StepCompletion,
    StepStatus,
};
use crate::{catalog::Versioned, environment::TemplateContext};
use rustman_domain::{
    catalog::Environment,
    request::{ProtocolDefinition, SocketIoAuthKind, SocketIoDefinition},
    scenario::{StepAction, STEP_CORRELATION_VARIABLE},
};
use rustman_protocol_api::*;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
pub trait SocketIoTransport: Send + Sync {
    fn validate(
        &self,
        config: &ProtocolConfig,
        operation: &ProtocolOperation,
    ) -> Result<(), ProtocolError>;
    fn open(&self) -> StreamSession;
}
pub struct SocketIoRunner {
    transport: Arc<dyn SocketIoTransport>,
    active: Mutex<Option<Arc<dyn ProtocolCommandPort>>>,
}
impl SocketIoRunner {
    pub fn new(transport: Arc<dyn SocketIoTransport>) -> Self {
        Self {
            transport,
            active: Default::default(),
        }
    }
    pub async fn finish_step(&self) -> Result<(), &'static str> {
        let commands = self
            .active
            .lock()
            .map_err(|_| "Socket.IO cleanup unavailable")?
            .clone();
        if let Some(commands) = commands {
            match tokio::time::timeout(Duration::from_secs(5), commands.shutdown()).await {
                Ok(Ok(())) => {
                    self.active
                        .lock()
                        .map_err(|_| "Socket.IO cleanup unavailable")?
                        .take();
                }
                _ => return Err("Socket.IO shutdown was not acknowledged; run stopped"),
            }
        }
        Ok(())
    }
    pub async fn execute(
        &self,
        action: &StepAction,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        http: &HttpRunnerExecutor,
        cancel: CancellationToken,
    ) -> StepCompletion {
        let mut result =
            StepCompletion::failed(RunProtocol::SocketIo, "Socket.IO preparation failed");
        let request = match super::rules::resolve_variables(request, &environment) {
            Ok(request) => request,
            Err(reason) => {
                result.detail = reason;
                return result;
            }
        };
        let ProtocolDefinition::SocketIo(input) = &request.definition.protocol else {
            return result;
        };
        let context = TemplateContext::capture(
            environment
                .as_ref()
                .into_iter()
                .flat_map(|e| e.value.entries.iter())
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
            (http.dynamic)(),
        )
        .with_precedence(
            request
                .definition
                .variables
                .iter()
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
        );
        let (config, operation) = match prepare(input, action, &context, http).await {
            Ok(prepared) => prepared,
            Err(reason) => {
                result.detail = reason;
                return result;
            }
        };
        let correlation = environment
            .as_ref()
            .and_then(|e| {
                e.value
                    .entries
                    .iter()
                    .find(|v| v.enabled && v.key == STEP_CORRELATION_VARIABLE)
            })
            .map(|v| v.value.as_str());
        if let StepAction::SocketIoEvent(reply) = action {
            let ProtocolOperation::SocketIoEmit { payload, .. } = &operation else {
                return result;
            };
            if correlation.is_none()
                || payload
                    .pointer(&reply.command_pointer)
                    .and_then(serde_json::Value::as_str)
                    != correlation
            {
                result.detail = "Socket.IO command must contain the generated STEP_CORRELATION_ID";
                return result;
            }
        }
        if self.transport.validate(&config, &operation).is_err() {
            return result;
        }
        if cancel.is_cancelled() {
            result.status = StepStatus::Canceled;
            return result;
        }
        let StreamSession {
            commands,
            mut events,
        } = {
            let Ok(mut owner) = self.active.lock() else {
                return result;
            };
            if owner.is_some() {
                result.detail = "Previous Socket.IO runtime is not closed";
                return result;
            }
            let session = self.transport.open();
            *owner = Some(session.commands.clone());
            session
        };
        let session = SessionId::new("scenario-socketio").expect("static session ID");
        let execution = ExecutionId::new();
        if commands
            .send(ProtocolCommand::Connect {
                session_id: session.clone(),
                config,
            })
            .is_err()
        {
            result.detail = "Socket.IO connection admission failed";
            return result;
        }
        let mut sent = false;
        let mut finished = false;
        let mut received = 0usize;
        let mut response = None;
        for _ in 0..256 {
            let event = tokio::select! {biased; ()=cancel.cancelled()=>{result.status=StepStatus::Canceled;result.detail="Socket.IO exchange canceled; remote outcome may be unknown";return result},event=events.recv()=>event};
            let (event, scoped) = match event {
                Some(ProtocolEvent::ExecutionEvent {
                    execution_id,
                    event,
                }) if execution_id == execution => (*event, true),
                Some(ProtocolEvent::ExecutionEvent { .. }) => continue,
                Some(event) => (event, false),
                None => {
                    result.detail = "Socket.IO event stream ended";
                    return result;
                }
            };
            match event {
                ProtocolEvent::ConnectionStateChanged {
                    session_id,
                    state: ConnectionState::Connected,
                    ..
                } if session_id == session && !sent => {
                    if commands
                        .send(ProtocolCommand::Execute {
                            session_id: session.clone(),
                            execution_id: execution,
                            operation: operation.clone(),
                        })
                        .is_err()
                    {
                        result.detail = "Socket.IO emit admission failed";
                        return result;
                    }
                    sent = true;
                }
                ProtocolEvent::SocketIoMessageReceived {
                    session_id,
                    destination,
                    payload,
                    attachments,
                    ..
                } if session_id == session => {
                    received = received.saturating_add(payload.len());
                    for attachment in &attachments {
                        received = received.saturating_add(attachment.len());
                    }
                    if received > 1024 * 1024 {
                        result.detail = "Socket.IO received data budget exceeded";
                        return result;
                    }
                    let matching = sent
                        && match action {
                            StepAction::SocketIoAck { .. } => scoped,
                            StepAction::SocketIoEvent(reply) => {
                                !scoped
                                    && destination == reply.event.trim()
                                    && serde_json::from_slice::<serde_json::Value>(&payload)
                                        .ok()
                                        .is_some_and(|v| {
                                            v.pointer(&reply.reply_pointer)
                                                .and_then(serde_json::Value::as_str)
                                                == correlation
                                        })
                            }
                            _ => false,
                        };
                    if matching && response.is_none() {
                        if !attachments.is_empty() {
                            result.detail="Binary Socket.IO replies are not supported by this scenario action";
                            return result;
                        }
                        response = Some(payload);
                    }
                }
                ProtocolEvent::ExecutionFinished {
                    session_id,
                    execution_id,
                    outcome,
                    ..
                } if session_id == session && execution_id == execution => {
                    if outcome != ExecutionOutcome::Completed {
                        result.detail =
                            "Socket.IO emit or ACK failed; remote outcome may be unknown";
                        return result;
                    }
                    finished = true;
                }
                ProtocolEvent::Error { .. } => {
                    result.detail = "Socket.IO transport or ACK failed; no retry performed";
                    return result;
                }
                ProtocolEvent::ConnectionStateChanged {
                    session_id,
                    state: ConnectionState::Disconnected | ConnectionState::Reconnecting,
                    ..
                } if session_id == session => {
                    result.detail = "Socket.IO disconnected before completion";
                    return result;
                }
                _ => {}
            }
            if finished {
                if let Some(body) = response.take() {
                    result.status = StepStatus::Passed;
                    result.detail = if matches!(action, StepAction::SocketIoAck { .. }) {
                        "Socket.IO ACK received; business outcome depends on configured checks"
                    } else {
                        "Socket.IO correlated event received"
                    };
                    super::rules::apply_bytes(&mut result, &body, &request.rules);
                    return result;
                }
            }
        }
        result.detail = "Socket.IO event budget exceeded";
        result
    }
}
async fn prepare(
    input: &SocketIoDefinition,
    action: &StepAction,
    context: &TemplateContext,
    http: &HttpRunnerExecutor,
) -> Result<(ProtocolConfig, ProtocolOperation), &'static str> {
    if !input.attachments.is_empty() {
        return Err("Socket.IO binary scenario actions are not supported");
    }
    let resolve = |value: &str| {
        context
            .resolve(value)
            .map_err(|_| "Socket.IO input variable is unavailable")
    };
    let auth = match crate::http_security::subscription_init(&input.namespace_auth, context)
        .map_err(|_| "Invalid Socket.IO namespace authentication")?
    {
        Some(value) => Some(value),
        None if input.auth_enabled && input.auth_kind == SocketIoAuthKind::Bearer => {
            let token = resolve(
                input
                    .auth_token
                    .value()
                    .ok_or("Socket.IO namespace token unavailable")?,
            )?;
            if token.trim().is_empty() {
                return Err("Socket.IO namespace token is empty");
            }
            Some(serde_json::json!({"token":token}))
        }
        None => None,
    };
    let secured = crate::http_security::prepare(
        &input.security,
        &resolve(input.url.trim())?,
        vec![],
        context,
        &http.preparation,
        http.artifacts.as_ref(),
    )
    .await
    .map_err(|_| "Socket.IO transport security preparation failed")?;
    let config = ProtocolConfig::SocketIo(SocketIoConnectionConfig {
        url: secured.url,
        path: resolve(&input.path)?,
        auth,
        headers: secured.headers,
        security: secured.transport,
    });
    let payload =
        crate::payloads::socketio_message(input.message_encoding, &resolve(&input.message)?)
            .map_err(|_| "Invalid Socket.IO payload")?;
    let event = resolve(input.event.trim())?;
    if event.trim().is_empty() || event.len() > 128 || event.chars().any(char::is_control) {
        return Err("Socket.IO event name must contain 1-128 bytes");
    }

    let operation = match action {
        StepAction::SocketIoAck { timeout_ms } if (1..=30000).contains(timeout_ms) => {
            ProtocolOperation::SocketIoEmitWithAck {
                event,
                payload,
                timeout_ms: *timeout_ms,
            }
        }
        StepAction::SocketIoEvent(_) => ProtocolOperation::SocketIoEmit { event, payload },
        _ => return Err("Invalid Socket.IO action"),
    };
    Ok((config, operation))
}
