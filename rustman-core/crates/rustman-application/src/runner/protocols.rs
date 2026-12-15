//! Finite protocol workflows; adapters and widgets never own collection policy.
use super::*;
use crate::{environment::TemplateContext, grpc::GrpcService, preparation::PreparedRequest};
use rustman_domain::request::{GraphqlDefinition, ProtocolDefinition, RequestDefinition};
use rustman_protocol_api::{
    grpc::GrpcEvent, HttpBodyPayload, HttpConnectionConfig, HttpMethod, ProtocolConfig,
    ProtocolOperation,
};

pub(crate) fn protocol_kind(definition: &RequestDefinition) -> RunProtocol {
    match definition.protocol {
        ProtocolDefinition::Nats(_) => RunProtocol::Nats,
        ProtocolDefinition::Redis(_) => RunProtocol::Redis,
        ProtocolDefinition::Serial(_) => RunProtocol::Serial,
        ProtocolDefinition::Tcp(_) => RunProtocol::Tcp,
        ProtocolDefinition::Udp(_) => RunProtocol::Udp,
        ProtocolDefinition::Coap(_) => RunProtocol::Coap,
        ProtocolDefinition::Industrial(_) => RunProtocol::Industrial,
        ProtocolDefinition::Graphql(_) => RunProtocol::Graphql,
        ProtocolDefinition::Grpc(_) => RunProtocol::Grpc,
        ProtocolDefinition::Websocket(_) => RunProtocol::WebSocket,
        ProtocolDefinition::Mqtt(_) => RunProtocol::Mqtt,
        ProtocolDefinition::Sse(_) => RunProtocol::Sse,
        ProtocolDefinition::SocketIo(_) => RunProtocol::SocketIo,
        _ => RunProtocol::Http,
    }
}

fn graphql_operation(query: &str, name: &str) -> Result<(), &'static str> {
    validate_graphql_operation(query, name, false)
}

pub(crate) fn validate_graphql_operation(query: &str, name: &str, subscription: bool) -> Result<(), &'static str> {
    use async_graphql_parser::types::{DocumentOperations, OperationType};
    if query.len() > 256 * 1024 {
        return Err("GraphQL query exceeds 256 KiB");
    }
    let document = async_graphql_parser::parse_query(query)
        .map_err(|_| "Invalid GraphQL operation document")?;
    let operation = match &document.operations {
        DocumentOperations::Single(operation) if name.is_empty() => Some(operation),
        DocumentOperations::Multiple(operations) if name.is_empty() && operations.len() == 1 => {
            operations.values().next()
        }
        DocumentOperations::Multiple(operations) => operations.get(name),
        _ => None,
    }
    .ok_or("Select exactly one named GraphQL operation")?;
    if (operation.node.ty == OperationType::Subscription) != subscription {
        return Err("Choose the action matching the selected GraphQL operation");
    }
    Ok(())
}

pub fn request_support(
    definition: &RequestDefinition,
    grpc: Option<&GrpcService>,
) -> Result<(), &'static str> {
    match &definition.protocol {
        ProtocolDefinition::Redis(_) => Err("Redis is available in the interactive client only"),
        ProtocolDefinition::Nats(_) => Err("NATS is available in the interactive client only"),
        ProtocolDefinition::Http(_) => Ok(()),
        ProtocolDefinition::Mqtt(input) => super::mqtt::request_support(input),
        ProtocolDefinition::Websocket(input) => super::websocket::request_support(input),
        ProtocolDefinition::Graphql(input) => {
            graphql_operation(&input.query, &input.operation_name)
        }
        ProtocolDefinition::Grpc(input) => {
            let grpc = grpc.ok_or("gRPC execution service is unavailable")?;
            let schema = grpc
                .inspect(&input.descriptors)
                .map_err(|_| "Discover or import and save the gRPC schema first")?;
            let method = schema
                .methods
                .iter()
                .find(|m| m.path == input.method)
                .ok_or("Save a valid gRPC method first")?;
            if method.client_streaming || method.server_streaming {
                Err("Streaming gRPC methods are not supported in Runner")
            } else {
                Ok(())
            }
        }
        _ => Err("Runner supports HTTP, GraphQL query/mutation, unary gRPC explicit WebSocket echo and MQTT scenarios"),
    }
}

pub struct MixedRunnerExecutor {
    pub raw: super::raw::RawRunner,
    pub coap: super::coap::CoapRunner,
    pub industrial: super::industrial::IndustrialRunner,
    pub finite: super::finite_streams::FiniteStreams,
    pub http: HttpRunnerExecutor,
    pub grpc: GrpcService,
    pub websocket: super::websocket::WebSocketRunner,
    pub mqtt: super::mqtt::MqttRunner,
    pub socketio: super::socketio::SocketIoRunner,
    pub streams: super::scenario::streams::StreamRunner,
}

#[async_trait::async_trait]
impl RunnerExecutor for MixedRunnerExecutor {
    async fn execute_action(
        &self,
        position: usize,
        action: &rustman_domain::scenario::StepAction,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        if matches!(action,rustman_domain::scenario::StepAction::SerialExchange{..}|rustman_domain::scenario::StepAction::TcpExchange{..}|rustman_domain::scenario::StepAction::UdpExchange) {return self.raw.execute(action,request,environment,&self.http,cancellation).await;}
        if let rustman_domain::scenario::StepAction::CoapExchange {code} = action { return self.coap.execute(code,request,environment,&self.http,cancellation).await; }
        if matches!(action, rustman_domain::scenario::StepAction::ModbusWriteReadback{..} | rustman_domain::scenario::StepAction::IndustrialRead | rustman_domain::scenario::StepAction::OpcUaNotifications {..}) { return self.industrial.execute(action, request, environment, &self.http, cancellation).await; }
        if matches!(action, rustman_domain::scenario::StepAction::GraphqlSubscription {..} | rustman_domain::scenario::StepAction::GrpcServerStream {..} | rustman_domain::scenario::StepAction::GrpcInputStream {..}) {
            return self.finite.execute(action, request, environment, &self.http, &self.grpc, cancellation).await;
        }
        if matches!(action, rustman_domain::scenario::StepAction::SseListen(_) | rustman_domain::scenario::StepAction::AwaitEvent(_) | rustman_domain::scenario::StepAction::CloseListener {..}) {
            return self.streams.execute(action, request, environment, &self.http, cancellation).await;
        }
        if matches!(action, rustman_domain::scenario::StepAction::SocketIoAck {..} | rustman_domain::scenario::StepAction::SocketIoEvent(_)) {
            return self.socketio.execute(action,request,environment,&self.http,cancellation).await;
        }
        let rustman_domain::scenario::StepAction::MqttCommand(reply) = action else {
            return self.execute_at(position, request, environment, cancellation).await;
        };
        let request = match super::rules::resolve_variables(request, &environment) {
            Ok(value) => value,
            Err(reason) => return StepCompletion::failed(RunProtocol::Mqtt, reason),
        };
        let Some(correlation) = environment.as_ref().and_then(|e| e.value.entries.iter().find(|v| v.enabled && v.key == rustman_domain::scenario::STEP_CORRELATION_VARIABLE)).map(|v| v.value.clone()) else {
            return StepCompletion::failed(RunProtocol::Mqtt, "Run correlation is unavailable");
        };
        let context = TemplateContext::capture(
            environment.as_ref().into_iter().flat_map(|e| e.value.entries.iter())
                .filter(|e| e.enabled).map(|e| (e.key.as_str(), e.value.as_str())),
            (self.http.dynamic)(),
        ).with_precedence(request.definition.variables.iter().filter(|e| e.enabled).map(|e| (e.key.as_str(), e.value.as_str())));
        self.mqtt.execute_command(&request, context, &self.http, reply, &correlation, cancellation).await
    }
    async fn finish_iteration(&self, iteration:u16, row:Option<u16>) -> Result<(), &'static str> {
        self.streams.finish_iteration(iteration,row).await
    }
    fn listener_cleanup(&self) -> Vec<super::scenario::scopes::ScopeCleanup> { self.streams.cleanup() }
    async fn finish_step(&self) -> Result<(), &'static str> {
        let websocket = self.websocket.finish_step().await;
        let mqtt = self.mqtt.finish_step().await;
        let socketio = self.socketio.finish_step().await;
        let finite = self.finite.finish_step().await;
        let industrial = self.industrial.finish_step().await;
        let coap = self.coap.finish_step().await;
        let raw = self.raw.finish_step().await;
        websocket.and(mqtt).and(socketio).and(finite).and(industrial).and(coap).and(raw)
    }
    async fn execute(
        &self,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        if let Err(reason) = request_support(&request.definition, Some(&self.grpc)) {
            return StepCompletion::failed(protocol_kind(&request.definition), reason);
        }
        let context = TemplateContext::capture(
            environment
                .as_ref()
                .into_iter()
                .flat_map(|e| e.value.entries.iter())
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
            (self.http.dynamic)(),
        )
        .with_precedence(
            request
                .definition
                .variables
                .iter()
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
        );
        match &request.definition.protocol {
            ProtocolDefinition::Http(_) => {
                self.http.execute(request, environment, cancellation).await
            }
            ProtocolDefinition::Websocket(_) => {
                self.websocket
                    .execute(request, context, &self.http, cancellation)
                    .await
            }
            ProtocolDefinition::Mqtt(_) => {
                self.mqtt.execute(request, context, &self.http, cancellation).await
            }
            ProtocolDefinition::Graphql(input) => {
                self.graphql(request.id, input, &context, &request.rules, cancellation)
                    .await
            }
            ProtocolDefinition::Grpc(input) => {
                self.grpc(input, &context, &request.rules, cancellation)
                    .await
            }
            _ => StepCompletion::failed(protocol_kind(&request.definition), "Unsupported protocol"),
        }
    }
}

impl MixedRunnerExecutor {
    async fn graphql(
        &self,
        id: RequestId,
        input: &GraphqlDefinition,
        context: &TemplateContext,
        rules: &rustman_domain::runner_rules::StepRules,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        let prepared = self.prepare_graphql(input, context).await;
        let (prepared, security) = match prepared {
            Ok(value) => value,
            Err(reason) => return StepCompletion::failed(RunProtocol::Graphql, reason),
        };
        let mut completion = tokio::select! {
            biased;
            () = security.credentials_invalidated() => return StepCompletion::failed(RunProtocol::Graphql, "GraphQL session credentials expired or changed"),
            value = crate::http_execution::execute_http(id, ExecutionId::new(), prepared, cancellation, false, self.http.transport.as_ref()) => value,
        };
        if completion.response.binary.is_some() {
            return StepCompletion::failed(RunProtocol::Graphql, "GraphQL returned a non-text response");
        }
        let body = std::mem::take(&mut completion.response.body);
        let valid = graphql_response_passes(&body);
        let mut summary = StepCompletion::from_http(completion);
        summary.protocol = RunProtocol::Graphql;
        if summary.status == StepStatus::Passed
            && (!valid || !summary.http_status.is_some_and(|c| (200..300).contains(&c)))
        {
            summary.status = StepStatus::Failed;
        }
        summary.detail = match summary.status {
            StepStatus::Passed => "GraphQL response passed without errors",
            StepStatus::Canceled => "GraphQL request canceled",
            StepStatus::TimedOut => "GraphQL request timed out",
            _ => "GraphQL transport, response or operation failed",
        };
        super::rules::apply(&mut summary, &body, rules);
        summary
    }

    async fn prepare_graphql(
        &self,
        input: &GraphqlDefinition,
        context: &TemplateContext,
    ) -> Result<(PreparedRequest, rustman_protocol_api::HttpSecurityConfig), &'static str> {
        if !(100..=300000).contains(&input.operation_timeout_ms) {
            return Err("Invalid GraphQL operation timeout");
        }
        let resolve = |text: &str| {
            context
                .resolve(text)
                .map_err(|_| "GraphQL variable resolution failed")
        };
        let query = resolve(&input.query)?;
        let name = resolve(&input.operation_name)?;
        graphql_operation(&query, &name)?;
        let variables: serde_json::Value = if input.variables.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(&resolve(&input.variables)?)
                .map_err(|_| "Invalid GraphQL variables JSON")?
        };
        if !variables.is_object() {
            return Err("GraphQL variables must be an object");
        }
        let mut auth = input.auth.clone();
        if input.security.authentication.is_some() {
            auth.enabled = false;
        }
        let headers = crate::stream_preparation::prepare_headers(&input.headers, &auth, context)
            .map_err(|_| "GraphQL headers or credentials are invalid")?;
        let mut secured = crate::http_security::prepare(
            &input.security,
            &resolve(&input.url)?,
            headers,
            context,
            &self.http.preparation,
            self.http.artifacts.as_ref(),
        )
        .await
        .map_err(|_| "GraphQL security preparation failed")?;
        secured
            .transport
            .validate_credentials()
            .map_err(|_| "GraphQL session credentials changed")?;
        secured.headers.retain(|(k, _)| {
            !k.eq_ignore_ascii_case("content-type") && !k.eq_ignore_ascii_case("accept")
        });
        secured
            .headers
            .push(("content-type".into(), "application/json".into()));
        secured.headers.push((
            "accept".into(),
            "application/graphql-response+json, application/json".into(),
        ));
        let body = serde_json::to_vec(&serde_json::json!({"query":query,"variables":variables,"operationName":if name.is_empty(){None}else{Some(name)}})).map_err(|_|"Invalid GraphQL payload")?;
        if body.len() > 1024 * 1024 {
            return Err("GraphQL payload exceeds 1 MiB");
        }
        let config = HttpConnectionConfig {
            tls: secured.transport.tls.clone(),
            follow_redirects: false,
            timeout_ms: input.operation_timeout_ms as u32,
            store_received_cookies: false,
            http_proxy: secured.transport.http_proxy.clone(),
            https_proxy: secured.transport.https_proxy.clone(),
            accept_invalid_certificates: false,
            accept_invalid_hostnames: false,
            max_response_bytes: 16 * 1024 * 1024,
        };
        Ok((
            PreparedRequest {
                config: ProtocolConfig::Http(config),
                operation: ProtocolOperation::HttpRequest {
                    method: HttpMethod::Post,
                    url: secured.url,
                    headers: secured.headers,
                    body: HttpBodyPayload::Bytes(body),
                },
            },
            secured.transport,
        ))
    }

    async fn grpc(
        &self,
        input: &rustman_domain::request::GrpcDefinition,
        context: &TemplateContext,
        rules: &rustman_domain::runner_rules::StepRules,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        let mut result =
            StepCompletion::failed(RunProtocol::Grpc, "gRPC preparation or transport failed");
        let Ok((mut connection, message)) = crate::grpc::resolve_input(input, context) else {
            return result;
        };
        if input.security.use_workspace_proxy {
            result.detail = "gRPC proxies are not supported";
            return result;
        }
        let Ok(secured) = crate::http_security::prepare(
            &input.security,
            &connection.endpoint,
            connection.metadata,
            context,
            &self.http.preparation,
            self.http.artifacts.as_ref(),
        )
        .await
        else {
            return result;
        };
        connection.endpoint = secured.url;
        connection.metadata = secured
            .headers
            .into_iter()
            .map(|(key, value)| (key.to_ascii_lowercase(), value))
            .collect();
        connection.security = secured.transport;
        let Ok(schema) = self.grpc.inspect(&input.descriptors) else {
            return result;
        };
        let Ok((_control, mut call)) =
            self.grpc
                .start(connection, schema, input.method.clone(), message)
        else {
            return result;
        };
        result.detail = "gRPC transport failed";
        let mut count = 0;
        let mut body = String::new();
        loop {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => { result.status = StepStatus::Canceled; result.detail = "gRPC call canceled"; return result; }
                event = call.events.recv() => match event {
                    Some(GrpcEvent::Message(value)) => { body=value; count += 1; if count > 1 { result.detail = "Unary gRPC returned multiple messages"; return result; } }
                    Some(GrpcEvent::Headers(_)) => {}
                    None => break,
                }
            }
        }
        while call.outcome.borrow().is_none() {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => { result.status = StepStatus::Canceled; result.detail = "gRPC call canceled"; return result; }
                changed = call.outcome.changed() => { if changed.is_err() { return result; } }
            }
        }
        let outcome = call.outcome.borrow().clone().unwrap();
        result.grpc_status = Some(outcome.code);
        result.status = match outcome.code {
            0 if count == 1 => StepStatus::Passed,
            4 => StepStatus::TimedOut,
            _ => StepStatus::Failed,
        };
        result.detail = match result.status {
            StepStatus::Passed => "Unary gRPC completed with OK",
            StepStatus::TimedOut => "gRPC deadline exceeded",
            _ => "gRPC status or unary response failed",
        };
        super::rules::apply(&mut result, &body, rules);
        result
    }
}

pub(crate) fn graphql_response_passes(body: &str) -> bool {
    let Ok(serde_json::Value::Object(value)) = serde_json::from_str(body) else {
        return false;
    };
    value
        .get("data")
        .is_some_and(|v| v.is_object() || v.is_null())
        && value
            .get("errors")
            .is_none_or(|errors| errors.as_array().is_some_and(Vec::is_empty))
}
