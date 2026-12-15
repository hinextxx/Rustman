//! Finite prefixes over existing subscription and gRPC ports, never background monitors.
use super::{
    scenario::streams::StreamSession, HttpRunnerExecutor, RunProtocol, RunRequest, StepCompletion,
    StepStatus,
};
use crate::{catalog::Versioned, environment::TemplateContext, grpc::GrpcService};
use rustman_domain::{
    catalog::Environment,
    request::{GraphqlDefinition, GrpcDefinition, ProtocolDefinition},
    runner_rules::StepRules,
    scenario::StepAction,
};
use rustman_protocol_api::{
    grpc::{GrpcEvent, GrpcOutcome},
    *,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub trait GraphqlTransport: Send + Sync {
    fn validate(&self, config: &ProtocolConfig) -> Result<(), ProtocolError>;
    fn open(&self) -> StreamSession;
}
#[derive(Clone)]
enum Active {
    Graphql(Arc<dyn ProtocolCommandPort>),
    Grpc {
        cancel: CancellationToken,
        outcome: watch::Receiver<Option<GrpcOutcome>>,
    },
}
pub struct FiniteStreams {
    transport: Arc<dyn GraphqlTransport>,
    active: Mutex<Option<Active>>,
}
impl FiniteStreams {
    pub fn new(transport: Arc<dyn GraphqlTransport>) -> Self {
        Self {
            transport,
            active: Default::default(),
        }
    }
    pub async fn finish_step(&self) -> Result<(), &'static str> {
        let active = self
            .active
            .lock()
            .map_err(|_| "Finite stream cleanup unavailable")?
            .clone();
        let Some(active) = active else { return Ok(()) };
        let cleanup = async move {
            match active {
                Active::Graphql(port) => port.shutdown().await.map_err(|_| ()),
                Active::Grpc {
                    cancel,
                    mut outcome,
                } => {
                    cancel.cancel();
                    loop {
                        if outcome.borrow().is_some() {
                            return Ok(());
                        }
                        outcome.changed().await.map_err(|_| ())?;
                    }
                }
            }
        };
        if !matches!(
            tokio::time::timeout(Duration::from_secs(5), cleanup).await,
            Ok(Ok(()))
        ) {
            return Err("Finite stream shutdown was not acknowledged; run stopped");
        }
        self.active
            .lock()
            .map_err(|_| "Finite stream cleanup unavailable")?
            .take();
        Ok(())
    }
    pub async fn execute(
        &self,
        action: &StepAction,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        http: &HttpRunnerExecutor,
        grpc: &GrpcService,
        cancel: CancellationToken,
    ) -> StepCompletion {
        let (messages, inputs) = match action {
            StepAction::GraphqlSubscription { messages }
            | StepAction::GrpcServerStream { messages } => (*messages, None),
            StepAction::GrpcInputStream {
                messages,
                responses,
            } => (*responses, Some(messages.as_slice())),
            _ => return StepCompletion::failed(RunProtocol::Grpc, "Unexpected stream action"),
        };
        let protocol = super::protocols::protocol_kind(&request.definition);
        let failed = |reason| StepCompletion::failed(protocol, reason);
        if !(1..=100).contains(&messages) {
            return failed("Finite stream message count must be 1-100");
        }
        if self.active.lock().map_or(true, |owner| owner.is_some()) {
            return failed("Previous finite stream is not closed");
        }
        let request = match super::rules::resolve_variables(request, &environment) {
            Ok(r) => r,
            Err(e) => return failed(e),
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
        if cancel.is_cancelled() {
            let mut result = failed("Finite stream canceled");
            result.status = StepStatus::Canceled;
            return result;
        }
        match &request.definition.protocol {
            ProtocolDefinition::Graphql(input) => {
                self.graphql(input, &context, http, messages, &request.rules, cancel)
                    .await
            }
            ProtocolDefinition::Grpc(input) => {
                self.grpc(
                    input,
                    &context,
                    http,
                    grpc,
                    messages,
                    inputs,
                    &request.rules,
                    cancel,
                )
                .await
            }
            _ => failed("Finite stream action does not match protocol"),
        }
    }
    async fn graphql(
        &self,
        input: &GraphqlDefinition,
        context: &TemplateContext,
        http: &HttpRunnerExecutor,
        messages: u16,
        rules: &StepRules,
        cancel: CancellationToken,
    ) -> StepCompletion {
        let mut prefix = Prefix::new(RunProtocol::Graphql, messages);
        let (config, operation) = match prepare_graphql(input, context, http).await {
            Ok(v) => v,
            Err(e) => {
                prefix.result.detail = e;
                return prefix.result;
            }
        };
        if self.transport.validate(&config).is_err() {
            return prefix.result;
        }
        let StreamSession {
            commands,
            mut events,
        } = {
            let Ok(mut owner) = self.active.lock() else {
                return prefix.result;
            };
            if owner.is_some() {
                return prefix.result;
            }
            let session = self.transport.open();
            *owner = Some(Active::Graphql(session.commands.clone()));
            session
        };
        let session = SessionId::new("scenario-graphql").expect("static session ID");
        let execution = ExecutionId::new();
        if commands
            .send(ProtocolCommand::Connect {
                session_id: session.clone(),
                config,
            })
            .is_err()
        {
            return prefix.result;
        }
        let mut sent = false;
        for _ in 0..256 {
            let event = tokio::select! {biased; ()=cancel.cancelled()=>{prefix.result.status=StepStatus::Canceled;prefix.result.detail="GraphQL subscription canceled";return prefix.result},event=events.recv()=>event};
            let event = match event {
                Some(ProtocolEvent::ExecutionEvent {
                    execution_id,
                    event,
                }) if execution_id == execution => *event,
                Some(ProtocolEvent::ExecutionEvent { .. }) => continue,
                Some(event) => event,
                None => break,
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
                        break;
                    }
                    sent = true;
                }
                ProtocolEvent::MessageReceived {
                    session_id,
                    kind: ProtocolKind::Graphql,
                    payload,
                    ..
                } if session_id == session && sent => {
                    if !std::str::from_utf8(&payload)
                        .is_ok_and(super::protocols::graphql_response_passes)
                    {
                        prefix.result.status = StepStatus::Failed;
                        prefix.result.detail = "GraphQL subscription returned operation errors";
                        prefix.result.extracted.clear();
                        return prefix.result;
                    }
                    if prefix.accept(&payload, rules) {
                        return prefix.result;
                    }
                }
                ProtocolEvent::Error { .. } | ProtocolEvent::ExecutionFinished { .. } => break,
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Disconnected,
                    ..
                } => break,
                _ => {}
            }
        }
        prefix.incomplete(
            "GraphQL subscription ended before the requested prefix; no retry performed",
        )
    }
    #[allow(clippy::too_many_arguments)]
    async fn grpc(
        &self,
        input: &GrpcDefinition,
        context: &TemplateContext,
        http: &HttpRunnerExecutor,
        grpc: &GrpcService,
        messages: u16,
        inputs: Option<&[String]>,
        rules: &StepRules,
        cancel: CancellationToken,
    ) -> StepCompletion {
        let mut prefix = Prefix::new(RunProtocol::Grpc, messages);
        if (if inputs.is_some() {
            validate_grpc_inputs(input, grpc, messages).map(|_| ())
        } else {
            validate_grpc(input, grpc)
        })
        .is_err()
        {
            return prefix.result;
        }
        let Ok((mut connection, message)) = crate::grpc::resolve_input(input, context) else {
            return prefix.result;
        };
        if input.security.use_workspace_proxy {
            prefix.result.detail = "gRPC proxies are not supported";
            return prefix.result;
        }
        let Ok(secured) = crate::http_security::prepare(
            &input.security,
            &connection.endpoint,
            connection.metadata,
            context,
            &http.preparation,
            http.artifacts.as_ref(),
        )
        .await
        else {
            return prefix.result;
        };
        connection.endpoint = secured.url;
        connection.metadata = secured
            .headers
            .into_iter()
            .map(|(k, v)| (k.to_ascii_lowercase(), v))
            .collect();
        connection.security = secured.transport;
        let Ok(schema) = grpc.inspect(&input.descriptors) else {
            return prefix.result;
        };
        let additional = inputs.unwrap_or_default();
        if additional.len() > 99
            || message.len() + additional.iter().map(String::len).sum::<usize>() > 1024 * 1024
            || additional
                .iter()
                .any(|m| grpc.validate_message(&schema, &input.method, m).is_err())
        {
            prefix.result.detail = "Invalid or oversized gRPC input sequence; no call started";
            return prefix.result;
        }
        let client_only = inputs.is_some()
            && !schema
                .methods
                .iter()
                .find(|m| m.path == input.method)
                .is_some_and(|m| m.server_streaming);
        let (mut control, mut call) = {
            let Ok(mut owner) = self.active.lock() else {
                return prefix.result;
            };
            if owner.is_some() {
                return prefix.result;
            }
            let Ok((control, call)) = grpc.start(connection, schema, input.method.clone(), message)
            else {
                return prefix.result;
            };
            *owner = Some(Active::Grpc {
                cancel: call.cancellation.clone(),
                outcome: call.outcome.clone(),
            });
            (control, call)
        };
        let mut next = 0usize;
        let mut complete = false;
        let mut received_bytes = 0usize;
        let mut event_count = 0usize;
        if inputs.is_some() && additional.is_empty() {
            control.finish_sending();
        }
        loop {
            if complete && next == additional.len() && !client_only {
                return prefix.result;
            }
            let event = tokio::select! {
                biased;
                ()=cancel.cancelled()=>{prefix.result.status=StepStatus::Canceled;prefix.result.detail="gRPC stream canceled; remote outcome may be unknown";return prefix.result;},
                sent=async {if let Some(message)=additional.get(next){control.send_wait(message.clone()).await}else{std::future::pending().await}}=>{
                    if sent.is_err(){return prefix.incomplete("gRPC input stream closed before all messages were admitted");}
                    next+=1;
                    if next==additional.len(){control.finish_sending();}
                    continue;
                },
                event=call.events.recv()=>event,
            };
            let Some(event) = event else {
                break;
            };
            event_count += 1;
            if event_count > 256 {
                return prefix.incomplete("gRPC event budget exceeded");
            }
            if let GrpcEvent::Message(body) = event {
                received_bytes += body.len();
                if received_bytes > 1024 * 1024 {
                    return prefix.incomplete("Finite stream delivered data exceeds 1 MiB");
                }
                if complete {
                    if client_only {
                        return prefix
                            .incomplete("Client-stream method returned more than one message");
                    }
                    continue;
                }
                if prefix.accept(body.as_bytes(), rules) {
                    if prefix.result.status != StepStatus::Passed {
                        return prefix.result;
                    }
                    complete = true;
                }
            }
        }
        while call.outcome.borrow().is_none() {
            tokio::select! {biased; ()=cancel.cancelled()=>{prefix.result.status=StepStatus::Canceled;return prefix.result},changed=call.outcome.changed()=>{if changed.is_err(){break}}}
        }
        let outcome = call.outcome.borrow().clone();
        if client_only
            && complete
            && next == additional.len()
            && outcome.as_ref().is_some_and(|o| o.code == 0)
        {
            prefix.result.grpc_status = Some(0);
            prefix.result.detail = "gRPC input stream half-closed; final successful reply checked";
            return prefix.result;
        }
        let mut result =
            prefix.incomplete("gRPC stream ended before the requested successful reply sequence");
        if let Some(outcome) = outcome {
            result.grpc_status = Some(outcome.code);
            if outcome.code == 4 {
                result.status = StepStatus::TimedOut;
                result.detail = "gRPC stream deadline exceeded"
            }
        }
        result
    }
}

pub(crate) fn validate_grpc(
    input: &GrpcDefinition,
    grpc: &GrpcService,
) -> Result<(), &'static str> {
    let schema = grpc
        .inspect(&input.descriptors)
        .map_err(|_| "Discover or import and save the gRPC schema first")?;
    let method = schema
        .methods
        .iter()
        .find(|m| m.path == input.method)
        .ok_or("Save a valid gRPC method first")?;
    if method.client_streaming || !method.server_streaming {
        return Err("Choose a server-streaming method with one input message");
    }
    Ok(())
}

pub(crate) fn validate_grpc_inputs(
    input: &GrpcDefinition,
    grpc: &GrpcService,
    responses: u16,
) -> Result<bool, &'static str> {
    let schema = grpc
        .inspect(&input.descriptors)
        .map_err(|_| "Save a gRPC schema first")?;
    let method = schema
        .methods
        .iter()
        .find(|m| m.path == input.method)
        .ok_or("Save a valid gRPC method")?;
    if !method.client_streaming || (!method.server_streaming && responses != 1) {
        return Err("Choose a client-streaming method; client-only streams require one reply");
    }
    Ok(method.server_streaming)
}

pub(crate) struct Prefix {
    pub(crate) result: StepCompletion,
    remaining: u16,
    bytes: usize,
}
impl Prefix {
    pub(crate) fn new(protocol: RunProtocol, remaining: u16) -> Self {
        Self {
            result: StepCompletion::failed(protocol, "Finite stream preparation failed"),
            remaining,
            bytes: 0,
        }
    }
    pub(crate) fn accept(&mut self, body: &[u8], rules: &StepRules) -> bool {
        self.bytes = self.bytes.saturating_add(body.len());
        if self.bytes > 1024 * 1024 {
            self.result.status = StepStatus::Failed;
            self.result.detail = "Finite stream delivered data exceeds 1 MiB";
            self.result.extracted.clear();
            return true;
        }
        // Keep one outcome per authored rule; counts accumulate and extraction uses the final message.
        self.result.rules.clear();
        self.result.extracted.clear();
        self.result.status = StepStatus::Passed;
        super::rules::apply_bytes(&mut self.result, body, rules);
        if self.result.status != StepStatus::Passed {
            return true;
        }
        self.remaining -= 1;
        if self.remaining == 0 {
            self.result.detail =
                "Finite message prefix passed; stream closed locally (not full-stream completion)";
            return true;
        }
        false
    }
    pub(crate) fn incomplete(mut self, detail: &'static str) -> StepCompletion {
        self.result.status = StepStatus::Failed;
        self.result.detail = detail;
        self.result.extracted.clear();
        self.result
    }
}
async fn prepare_graphql(
    input: &GraphqlDefinition,
    context: &TemplateContext,
    http: &HttpRunnerExecutor,
) -> Result<(ProtocolConfig, ProtocolOperation), &'static str> {
    let resolve = |v: &str| {
        context
            .resolve(v)
            .map_err(|_| "GraphQL input variable unavailable")
    };
    let query = resolve(&input.query)?;
    let name = resolve(&input.operation_name)?;
    super::protocols::validate_graphql_operation(&query, &name, true)?;
    let variables = if input.variables.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(&resolve(&input.variables)?)
            .map_err(|_| "Invalid GraphQL variables JSON")?
    };
    if !variables.is_object() {
        return Err("GraphQL variables must be an object");
    }
    if query.len() + variables.to_string().len() > 1024 * 1024 {
        return Err("GraphQL input exceeds 1 MiB");
    }
    let mut auth = input.auth.clone();
    if input.security.authentication.is_some() {
        auth.enabled = false
    }
    let headers = crate::stream_preparation::prepare_headers(&input.headers, &auth, context)
        .map_err(|_| "Invalid GraphQL headers")?;
    let secured = crate::http_security::prepare(
        &input.security,
        &resolve(&input.url)?,
        headers,
        context,
        &http.preparation,
        http.artifacts.as_ref(),
    )
    .await
    .map_err(|_| "GraphQL security preparation failed")?;
    let config = GraphqlConnectionConfig {
        url: secured.url,
        headers: secured.headers,
        security: secured.transport,
        operation_timeout_ms: input.operation_timeout_ms,
        connection_init: crate::http_security::subscription_init(&input.connection_init, context)
            .map_err(|_| "Invalid GraphQL connection authentication")?,
    };
    let operation = ProtocolOperation::GraphqlSubscription {
        connection: None,
        query,
        variables,
        operation_name: (!name.is_empty()).then_some(name),
        headers: config.headers.clone(),
    };
    Ok((ProtocolConfig::Graphql(config), operation))
}
