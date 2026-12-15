//! Run-owned listeners survive step waits but never an iteration boundary.
use super::scopes::*;
use crate::{
    catalog::Versioned,
    environment::TemplateContext,
    runner::{HttpRunnerExecutor, RunProtocol, RunRequest, StepCompletion, StepStatus},
};
use rustman_domain::{catalog::Environment, request::ProtocolDefinition, scenario::StepAction};
use rustman_protocol_api::*;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

pub struct StreamSession {
    pub commands: Arc<dyn ProtocolCommandPort>,
    pub events: Box<dyn ProtocolEventSource>,
}
pub trait StreamTransport: Send + Sync {
    fn validate(&self, config: &ProtocolConfig) -> Result<(), ProtocolError>;
    fn open(&self) -> StreamSession;
}
pub struct StreamRunner {
    transport: Arc<dyn StreamTransport>,
    scopes: ListenerScopes,
    cleanup: Mutex<Vec<ScopeCleanup>>,
}
impl StreamRunner {
    pub fn new(transport: Arc<dyn StreamTransport>) -> Self {
        Self {
            transport,
            scopes: Default::default(),
            cleanup: Default::default(),
        }
    }
    pub fn cleanup(&self) -> Vec<ScopeCleanup> {
        // Transfer terminal outcomes to one report; executor reuse cannot leak old rows.
        self.cleanup.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
    }
    pub async fn finish_iteration(
        &self,
        iteration: u16,
        dataset_row: Option<u16>,
    ) -> Result<(), &'static str> {
        let outcomes = self.scopes.close_all().await;
        let failed = outcomes
            .iter()
            .any(|(_, outcome)| *outcome == Cleanup::Unacknowledged);
        self.cleanup
            .lock()
            .map_err(|_| "Listener cleanup state unavailable")?
            .extend(outcomes.into_iter().map(|(scope, outcome)| ScopeCleanup {
                iteration,
                dataset_row,
                scope,
                outcome,
            }));
        if failed {
            Err("Listener shutdown was not acknowledged")
        } else {
            Ok(())
        }
    }
    pub async fn execute(
        &self,
        action: &StepAction,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        http: &HttpRunnerExecutor,
        cancel: CancellationToken,
    ) -> StepCompletion {
        let request = match crate::runner::rules::resolve_variables(request, &environment) {
            Ok(value) => value,
            Err(reason) => return StepCompletion::failed(RunProtocol::Sse, reason),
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
        let outcome = match action {
            StepAction::SseListen(listen) => {
                let ProtocolDefinition::Sse(input) = &request.definition.protocol else {
                    return StepCompletion::failed(
                        RunProtocol::Sse,
                        "Listen requires a saved SSE request",
                    );
                };
                let config = match prepare(input, &context, http).await {
                    Ok(config) => config,
                    Err(reason) => return StepCompletion::failed(RunProtocol::Sse, reason),
                };
                if self.transport.validate(&config).is_err() {
                    return StepCompletion::failed(
                        RunProtocol::Sse,
                        "Invalid SSE listener configuration",
                    );
                }
                match self.scopes.start(
                    &listen.scope,
                    Box::new(Driver {
                        transport: self.transport.clone(),
                        config,
                    }),
                    Duration::from_millis(listen.lifetime_ms),
                ) {
                    Ok(scope) => scope.wait_ready(&cancel).await.map(|_| None),
                    Err(fault) => Err(fault),
                }
            }
            StepAction::AwaitEvent(event) => {
                let expected = environment
                    .as_ref()
                    .and_then(|e| {
                        e.value
                            .entries
                            .iter()
                            .find(|v| v.enabled && v.key == event.variable)
                    })
                    .map(|v| v.value.clone());
                let Some(expected) = expected else {
                    return StepCompletion::failed(
                        RunProtocol::Sse,
                        "Event correlation variable is unavailable",
                    );
                };
                let scope = match self.scopes.get(&event.scope) {
                    Ok(scope) => scope,
                    Err(fault) => return failed(fault),
                };
                loop {
                    match scope.next(&cancel).await {
                        Ok(message) => {
                            let matches =
                                serde_json::from_slice::<serde_json::Value>(&message.body)
                                    .ok()
                                    .is_some_and(|v| {
                                        v.pointer(&event.pointer)
                                            .and_then(serde_json::Value::as_str)
                                            == Some(expected.as_str())
                                    });
                            if matches {
                                break Ok(Some(message.body));
                            }
                        }
                        Err(fault) => break Err(fault),
                    }
                }
            }
            StepAction::CloseListener { scope } => match self.scopes.get(scope) {
                Ok(scope) => match scope.close().await {
                    Cleanup::Acknowledged => Ok(None),
                    Cleanup::Unacknowledged => Err(ScopeFault::Unavailable),
                },
                Err(fault) => Err(fault),
            },
            _ => return StepCompletion::failed(RunProtocol::Sse, "Unsupported listener action"),
        };
        match outcome {
            Ok(body) => {
                let mut result =
                    StepCompletion::failed(RunProtocol::Sse, "SSE listener action completed");
                result.status = StepStatus::Passed;
                if let Some(body) = body {
                    crate::runner::rules::apply_bytes(&mut result, &body, &request.rules);
                }
                result
            }
            Err(fault) => failed(fault),
        }
    }
}
fn failed(fault: ScopeFault) -> StepCompletion {
    let mut result = StepCompletion::failed(
        RunProtocol::Sse,
        match fault {
            ScopeFault::Canceled => "Listener wait canceled",
            ScopeFault::TimedOut => "Listener lifetime exceeded",
            ScopeFault::Overflow => "Listener event or byte budget exceeded",
            ScopeFault::Ended => "Listener ended before a matching event",
            ScopeFault::Duplicate => "Listener scope already exists",
            ScopeFault::LimitExceeded => "Listener scope limit exceeded",
            ScopeFault::InvalidEvent => "Invalid listener event or configuration",
            ScopeFault::Transport => "Listener transport failed; no retry performed",
            ScopeFault::Unavailable => "Listener scope or acknowledged cleanup unavailable",
        },
    );
    use super::super::diagnostics::FailureStage;
    result.failure_stage = match fault {
        ScopeFault::Canceled => FailureStage::Canceled,
        ScopeFault::TimedOut => FailureStage::Deadline,
        ScopeFault::Transport => FailureStage::Transport,
        ScopeFault::Duplicate | ScopeFault::LimitExceeded => FailureStage::Preparation,
        ScopeFault::Overflow | ScopeFault::Ended | ScopeFault::InvalidEvent => FailureStage::Protocol,
        ScopeFault::Unavailable => FailureStage::Unknown,
    };
    result.status = match fault {
        ScopeFault::Canceled => StepStatus::Canceled,
        ScopeFault::TimedOut => StepStatus::TimedOut,
        _ => StepStatus::Failed,
    };
    result
}
async fn prepare(
    input: &rustman_domain::request::SseDefinition,
    context: &TemplateContext,
    http: &HttpRunnerExecutor,
) -> Result<ProtocolConfig, &'static str> {
    let mut input = input.clone();
    if input.options.security.authentication.is_some() {
        input.options.auth.enabled = false;
    }
    let mut config = crate::stream_preparation::prepare_sse_connection(&input, &[], context)
        .map_err(|_| "SSE endpoint, headers or credentials are invalid")?;
    let secured = crate::http_security::prepare(
        &input.options.security,
        &config.url,
        config.headers,
        context,
        &http.preparation,
        http.artifacts.as_ref(),
    )
    .await
    .map_err(|_| "SSE security preparation failed")?;
    config.url = secured.url;
    config.headers = secured.headers;
    config.security = secured.transport;
    Ok(ProtocolConfig::Sse(config))
}
struct Driver {
    transport: Arc<dyn StreamTransport>,
    config: ProtocolConfig,
}
#[async_trait::async_trait]
impl ListenerDriver for Driver {
    async fn run(self: Box<Self>, sink: ScopeSink, cancel: CancellationToken) -> ListenerExit {
        let mut session = self.transport.open();
        let id = SessionId::new("scenario-sse").expect("static session ID");
        let mut fault = None;
        if session
            .commands
            .send(ProtocolCommand::Connect {
                session_id: id.clone(),
                config: self.config,
            })
            .is_err()
        {
            fault = Some(ScopeFault::Transport);
        } else {
            loop {
                let event = tokio::select! {biased; ()=cancel.cancelled()=>break, event=session.events.recv()=>event};
                match event {
                    Some(ProtocolEvent::ConnectionStateChanged {
                        session_id,
                        state: ConnectionState::Connected,
                        ..
                    }) if session_id == id => sink.ready(),
                    Some(ProtocolEvent::MessageReceived {
                        session_id,
                        kind: ProtocolKind::Sse,
                        destination,
                        payload,
                    }) if session_id == id => {
                        if let Err(error) = sink.emit(ScopeEvent {
                            topic: Some(destination),
                            body: payload,
                            retained: false,
                        }) {
                            fault = Some(error);
                            break;
                        }
                    }
                    Some(ProtocolEvent::Error { .. }) | None => {
                        fault = Some(ScopeFault::Transport);
                        break;
                    }
                    Some(ProtocolEvent::ConnectionStateChanged {
                        session_id,
                        state: ConnectionState::Reconnecting | ConnectionState::Disconnected,
                        ..
                    }) if session_id == id => {
                        fault = Some(ScopeFault::Ended);
                        break;
                    }
                    _ => {}
                }
            }
        }
        let cleanup =
            match tokio::time::timeout(Duration::from_secs(5), session.commands.shutdown()).await {
                Ok(Ok(())) => Cleanup::Acknowledged,
                _ => Cleanup::Unacknowledged,
            };
        ListenerExit { fault, cleanup }
    }
}
