//! Finite byte exchanges over existing adapters; framing is explicit application policy.
use super::{
    scenario::streams::StreamSession, HttpRunnerExecutor, RunRequest, StepCompletion, StepStatus,
};
use crate::{
    catalog::Versioned,
    environment::TemplateContext,
    sockets::{prepare_socket_connection, prepare_socket_operation},
};
use rustman_domain::{
    catalog::Environment,
    request::ProtocolDefinition,
    scenario::{ReplyBoundary, StepAction},
};
use rustman_protocol_api::*;
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[async_trait::async_trait]
pub trait RawTransport: Send + Sync {
    async fn resolve(&self, address: &str) -> Result<SocketAddr, ProtocolError>;
    fn validate(
        &self,
        config: &ProtocolConfig,
        operation: &ProtocolOperation,
    ) -> Result<(), ProtocolError>;
    fn open(&self, kind: ProtocolKind) -> StreamSession;
}
pub struct RawRunner {
    transport: Arc<dyn RawTransport>,
    active: Mutex<Option<Arc<dyn ProtocolCommandPort>>>,
}
impl RawRunner {
    pub fn new(transport: Arc<dyn RawTransport>) -> Self {
        Self {
            transport,
            active: Default::default(),
        }
    }
    pub async fn finish_step(&self) -> Result<(), &'static str> {
        let port = self
            .active
            .lock()
            .map_err(|_| "Raw cleanup state unavailable")?
            .clone();
        if let Some(port) = port {
            if !matches!(
                tokio::time::timeout(Duration::from_secs(5), port.shutdown()).await,
                Ok(Ok(()))
            ) {
                return Err("Raw transport shutdown unacknowledged; run stopped");
            }
            self.active
                .lock()
                .map_err(|_| "Raw cleanup state unavailable")?
                .take();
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
        let protocol = super::protocols::protocol_kind(&request.definition);
        let mut result = StepCompletion::failed(protocol, "Raw exchange preparation failed");
        result.failure_stage = super::diagnostics::FailureStage::Preparation;
        let request = match super::rules::resolve_variables(request, &environment) {
            Ok(v) => v,
            Err(e) => {
                result.detail = e;
                return result;
            }
        };
        let context = TemplateContext::capture(
            environment
                .as_ref()
                .into_iter()
                .flat_map(|e| e.value.entries.iter())
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
            (http.dynamic)(),
        );
        let variables = &request.definition.variables;
        let prepared = match (&request.definition.protocol, action) {
            (ProtocolDefinition::Tcp(input), StepAction::TcpExchange { reply })
                if reply.validate().is_ok() =>
            {
                prepare_socket_connection(input, false, &context, variables).and_then(|config| {
                    prepare_socket_operation(input, false, &context, variables)
                        .map(|operation| (config, operation, Some(reply)))
                })
            }
            (ProtocolDefinition::Udp(input), StepAction::UdpExchange) => {
                prepare_socket_connection(input, true, &context, variables).and_then(|config| {
                    prepare_socket_operation(input, true, &context, variables)
                        .map(|operation| (config, operation, None))
                })
            }
            (ProtocolDefinition::Serial(input), StepAction::SerialExchange { reply })
                if reply.validate().is_ok() =>
            {
                let mut input = input.clone();
                let context = context.with_precedence(
                    variables
                        .iter()
                        .filter(|v| v.enabled)
                        .map(|v| (v.key.as_str(), v.value.as_str())),
                );
                let (Ok(device), Ok(payload)) = (
                    context.resolve(&input.port.device),
                    context.resolve(&input.payload),
                ) else {
                    return result;
                };
                input.port.device = device;
                input.payload = payload;
                crate::serial::serial_connection(&input).and_then(|config| {
                    crate::serial::serial_operation(&input)
                        .map(|operation| (config, operation, Some(reply)))
                })
            }
            _ => return result,
        };
        let Ok((config, mut operation, reply)) = prepared else {
            return result;
        };
        let expected_peer = if let ProtocolOperation::UdpSend { destination, .. } = &mut operation {
            let Ok(peer) = self.transport.resolve(destination).await else {
                return result;
            };
            if peer.ip().is_unspecified()
                || peer.ip().is_multicast()
                || peer.ip() == std::net::Ipv4Addr::BROADCAST
            {
                return result;
            }
            *destination = peer.to_string();
            Some(peer)
        } else {
            None
        };
        if self.transport.validate(&config, &operation).is_err() {
            return result;
        }
        let kind = config.kind();
        result.failure_stage = super::diagnostics::FailureStage::Transport;
        let StreamSession {
            commands,
            mut events,
        } = {
            let Ok(mut owner) = self.active.lock() else {
                return result;
            };
            if owner.is_some() {
                result.detail = "Previous raw step is not closed";
                return result;
            }
            let session = self.transport.open(kind);
            *owner = Some(session.commands.clone());
            session
        };
        let session_id = SessionId::new("scenario-raw").expect("static session ID");
        let execution_id = ExecutionId::new();
        if commands
            .send(ProtocolCommand::Connect {
                session_id: session_id.clone(),
                config,
            })
            .is_err()
        {
            return result;
        }
        let mut sent = false;
        let mut acknowledged = false;
        let mut buffer = Vec::new();
        let mut body = None;
        let mut received = 0usize;
        for _ in 0..256 {
            let event = tokio::select! {biased; ()=cancel.cancelled()=>{result.status=StepStatus::Canceled;result.detail="Raw exchange canceled; remote outcome may be unknown";return result;},e=events.recv()=>e};
            match event.map(ProtocolEvent::into_payload) {
                Some(ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                }) if !sent => {
                    if commands
                        .send(ProtocolCommand::Execute {
                            session_id: session_id.clone(),
                            execution_id,
                            operation: operation.clone(),
                        })
                        .is_err()
                    {
                        return result;
                    }
                    sent = true;
                }
                Some(ProtocolEvent::MessageReceived {
                    destination,
                    payload,
                    ..
                }) => {
                    received = received.saturating_add(payload.len());
                    if received > 1024 * 1024 {
                        result.failure_stage = super::diagnostics::FailureStage::Protocol;
                        result.detail = "Raw receive budget exceeded";
                        return result;
                    }
                    if !sent
                        || body.is_some()
                        || expected_peer
                            .is_some_and(|p| destination.parse::<SocketAddr>().ok() != Some(p))
                    {
                        continue;
                    }
                    if let Some(reply) = reply {
                        match receive_frame(&mut buffer, &payload, reply) {
                            Ok(frame) => body = frame,
                            Err(()) => {
                                result.failure_stage = super::diagnostics::FailureStage::Protocol;
                                result.detail = "Reply boundary exceeded its byte limit";
                                return result;
                            }
                        }
                    } else {
                        body = Some(payload);
                    }
                }
                Some(ProtocolEvent::ExecutionFinished {
                    execution_id: id,
                    outcome: ExecutionOutcome::Completed,
                    ..
                }) if id == execution_id => acknowledged = true,
                Some(ProtocolEvent::Error { .. })
                | Some(ProtocolEvent::ExecutionFinished {
                    outcome: ExecutionOutcome::Failed(_) | ExecutionOutcome::Canceled,
                    ..
                }) => {
                    result.detail = "Raw transport failed; no replay performed";
                    return result;
                }
                None
                | Some(ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Disconnected,
                    ..
                }) => {
                    result.detail = "Peer closed before a complete reply and send acknowledgment";
                    return result;
                }
                _ => {}
            }
            if acknowledged {
                if let Some(body) = body.as_ref() {
                    result.status = StepStatus::Passed;
                    result.detail = "One bounded reply received; no application replay";
                    super::rules::apply_bytes(&mut result, body, &request.rules);
                    return result;
                }
            }
        }
        result.detail = "Raw event budget exceeded";
        result.failure_stage = super::diagnostics::FailureStage::Protocol;
        result
    }
}

fn receive_frame(
    buffer: &mut Vec<u8>,
    payload: &[u8],
    reply: &ReplyBoundary,
) -> Result<Option<Vec<u8>>, ()> {
    let limit = match reply {
        ReplyBoundary::Bytes { count } => *count,
        ReplyBoundary::Delimiter { max_bytes, .. } => *max_bytes,
    } as usize;
    let remaining = limit.saturating_sub(buffer.len());
    buffer.extend_from_slice(&payload[..payload.len().min(remaining)]);
    match reply {
        ReplyBoundary::Bytes { count } if buffer.len() == *count as usize => {
            Ok(Some(std::mem::take(buffer)))
        }
        ReplyBoundary::Delimiter { bytes, .. } => {
            if let Some(index) = buffer
                .windows(bytes.len())
                .position(|window| window == bytes)
            {
                return Ok(Some(buffer[..index].to_vec()));
            }
            if buffer.len() == limit {
                Err(())
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}
