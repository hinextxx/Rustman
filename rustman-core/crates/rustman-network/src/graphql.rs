use std::collections::HashMap;
use std::convert::Infallible;
use std::future::IntoFuture;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use async_tungstenite::tungstenite::client::IntoClientRequest;
use async_tungstenite::tungstenite::http::{
    HeaderName as WsHeaderName, HeaderValue as WsHeaderValue,
};
use futures_util::StreamExt;
use graphql_ws_client::graphql::GraphqlOperation;
use graphql_ws_client::Client as GraphqlWsClient;
use reqwest::header::{HeaderName, HeaderValue};
use serde::Serialize;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;
use url::Url;

use super::state_events::{emit_connection_state, try_emit_connection_state};
use rustman_protocol_api::endpoint::parse_network_endpoint;
use rustman_protocol_api::ProtocolAdapter;
use rustman_protocol_api::{
    ConnectionState, GraphqlConnectionConfig, ProtocolConfig, ProtocolError, ProtocolEvent,
    ProtocolKind, ProtocolOperation, SessionId,
};

const INTROSPECTION_QUERY: &str = r#"
query IntrospectionQuery {
  __schema {
    queryType { name }
    mutationType { name }
    subscriptionType { name }
    types {
      kind
      name
      description
      fields(includeDeprecated: true) {
        name
        description
        args {
          name
          description
          defaultValue
          type { ...TypeRef }
        }
        type { ...TypeRef }
        isDeprecated
        deprecationReason
      }
      inputFields {
        name
        description
        defaultValue
        type { ...TypeRef }
      }
      interfaces { name }
      enumValues(includeDeprecated: true) {
        name
        description
        isDeprecated
        deprecationReason
      }
      possibleTypes { name }
    }
  }
}

fragment TypeRef on __Type {
  kind
  name
  ofType {
    kind
    name
    ofType {
      kind
      name
      ofType {
        kind
        name
        ofType {
          kind
          name
          ofType {
            kind
            name
            ofType {
              kind
              name
              ofType { kind name }
            }
          }
        }
      }
    }
  }
}
"#;

struct GraphqlSession {
    config: GraphqlConnectionConfig,
    connection_cancellation: CancellationToken,
    introspection_task: Option<AbortOnDropHandle<()>>,
}

impl Drop for GraphqlSession {
    fn drop(&mut self) {
        self.connection_cancellation.cancel();
    }
}

#[derive(Clone, Copy)]
enum GraphqlOperationType {
    Query,
    Subscription,
}

impl GraphqlOperationType {
    const fn label(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Subscription => "subscription",
        }
    }
}

#[derive(Serialize)]
struct DynamicGraphqlOperation {
    query: String,
    variables: serde_json::Value,
    #[serde(rename = "operationName", skip_serializing_if = "Option::is_none")]
    operation_name: Option<String>,
}

impl GraphqlOperation for DynamicGraphqlOperation {
    type Response = serde_json::Value;
    type Error = Infallible;

    fn decode(&self, data: serde_json::Value) -> Result<Self::Response, Self::Error> {
        Ok(data)
    }
}

#[derive(Default)]
pub struct GraphqlAdapter {
    sessions: HashMap<SessionId, GraphqlSession>,
    no_introspection: bool,
}

impl GraphqlAdapter {
    /// Explicit subscription scenarios do not issue unrelated introspection requests.
    pub fn without_introspection() -> Self {
        Self { no_introspection: true, ..Self::default() }
    }
}

#[async_trait]
impl ProtocolAdapter for GraphqlAdapter {
    fn kind(&self) -> ProtocolKind {
        ProtocolKind::Graphql
    }

    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        let ProtocolConfig::Graphql(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "Adapter configuration mismatch".into(),
            ));
        };
        validate_graphql_connection_config(config)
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
        let ProtocolConfig::Graphql(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "GraphQL adapter received a non-GraphQL configuration".to_string(),
            ));
        };
        validate_graphql_connection_config(&config)?;
        let client = crate::http_security::client_builder(&config.security, &config.url)?
            .build()
            .map_err(|error| ProtocolError::Transport(error.to_string()))?;
        let cancellation = CancellationToken::new();

        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Graphql,
            ConnectionState::Connecting,
        )
        .await;
        self.sessions.insert(
            session_id.clone(),
            GraphqlSession {
                config: config.clone(),
                connection_cancellation: cancellation.clone(),
                introspection_task: None,
            },
        );
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Graphql,
            ConnectionState::Connected,
        )
        .await;

        if self.no_introspection { return Ok(()); }
        let task = tokio::spawn(run_introspection(
            session_id.clone(),
            client,
            config,
            cancellation,
            events,
        ));
        self.sessions
            .get_mut(&session_id)
            .expect("admitted GraphQL session")
            .introspection_task = Some(AbortOnDropHandle::new(task));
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
            ProtocolKind::Graphql,
            ConnectionState::Disconnecting,
        );
        session.connection_cancellation.cancel();
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Graphql,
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
        let Some(session) = self.sessions.get_mut(session_id) else {
            return Err(ProtocolError::SessionNotFound(
                session_id.as_str().to_string(),
            ));
        };
        let (operation_type, query, variables, operation_name, headers, connection) = match operation {
            ProtocolOperation::GraphqlQuery {
                connection,
                query,
                variables,
                operation_name,
                headers,
            } => (
                GraphqlOperationType::Query,
                query,
                variables,
                operation_name,
                headers,
                connection,
            ),
            ProtocolOperation::GraphqlSubscription {
                connection,
                query,
                variables,
                operation_name,
                headers,
            } => (
                GraphqlOperationType::Subscription,
                query,
                variables,
                operation_name,
                headers,
                connection,
            ),
            _ => {
                return Err(ProtocolError::InvalidConfiguration(
                    "GraphQL adapter received a non-GraphQL operation".to_string(),
                ));
            }
        };
        if query.trim().is_empty() {
            return Err(ProtocolError::InvalidConfiguration(
                "GraphQL operation cannot be empty".to_string(),
            ));
        }

        let mut config = connection.unwrap_or_else(|| session.config.clone());
        config.headers = headers;
        validate_graphql_connection_config(&config)?;
        if matches!(operation_type, GraphqlOperationType::Subscription) {
            graphql_subscription_request(&config).map_err(ProtocolError::InvalidConfiguration)?;
        }
        let client = crate::http_security::client_builder(&config.security, &config.url)?.build()
            .map_err(|_| ProtocolError::Transport("Could not configure GraphQL HTTP transport".into()))?;
        let _ = events
            .send(ProtocolEvent::OperationQueued {
                session_id: session_id.clone(),
                kind: ProtocolKind::Graphql,
                description: format!("GraphQL {} started", operation_type.label()),
            })
            .await;
        let cancellation = session.connection_cancellation.child_token();
        match operation_type {
            GraphqlOperationType::Query => {
                run_query(
                    session_id.clone(),
                    client,
                    config,
                    cancellation,
                    DynamicGraphqlOperation {
                        query,
                        variables,
                        operation_name,
                    },
                    events,
                )
                .await
            }
            GraphqlOperationType::Subscription => {
                run_subscription(
                    session_id.clone(),
                    config,
                    cancellation,
                    query,
                    variables,
                    operation_name,
                    events,
                )
                .await
            }
        }
        .map_err(ProtocolError::Transport)
    }

    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError> {
        let session_ids: Vec<_> = self.sessions.keys().cloned().collect();
        for session_id in session_ids {
            self.disconnect(&session_id, events.clone()).await?;
        }
        Ok(())
    }
}

pub(crate) fn validate_graphql_connection_config(
    config: &GraphqlConnectionConfig,
) -> Result<(), ProtocolError> {
    config.security.validate_credentials()?;
    if !(100..=300_000).contains(&config.operation_timeout_ms) {
        return Err(ProtocolError::InvalidConfiguration("GraphQL operation timeout must be 100 to 300000 milliseconds".into()));
    }
    parse_network_endpoint("GraphQL", &config.url, &["http", "https"])?;
    for (name, value) in &config.headers {
        HeaderName::from_bytes(name.trim().as_bytes()).map_err(|error| {
            ProtocolError::InvalidConfiguration(format!("Invalid header name: {error}"))
        })?;
        HeaderValue::from_str(value).map_err(|error| {
            ProtocolError::InvalidConfiguration(format!("Invalid header value: {error}"))
        })?;
    }
    Ok(())
}

async fn run_introspection(
    session_id: SessionId,
    client: reqwest::Client,
    config: GraphqlConnectionConfig,
    cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
) {
    let result = send_request(
        &client,
        &config,
        INTROSPECTION_QUERY,
        serde_json::Value::Object(Default::default()),
        None,
        &cancellation,
    )
    .await;
    match result {
        Ok(response) if !(200..300).contains(&response.status_code) => {
            emit_error(&events, session_id, format!("GraphQL schema request returned HTTP {}", response.status_code)).await;
        }
        Ok(response) => match serde_json::from_slice::<serde_json::Value>(&response.body) {
            Ok(schema) if schema.pointer("/data/__schema").is_some() => {
                let _ = events
                    .send(ProtocolEvent::SchemaReceived {
                        session_id,
                        kind: ProtocolKind::Graphql,
                        schema,
                    })
                    .await;
            }
            Ok(schema) => {
                let message = schema
                    .get("errors")
                    .and_then(|errors| serde_json::to_string(errors).ok())
                    .unwrap_or_else(|| "Response did not contain a GraphQL schema".to_string());
                emit_error(
                    &events,
                    session_id,
                    format!("Introspection failed: {message}"),
                )
                .await;
            }
            Err(error) => {
                emit_error(
                    &events,
                    session_id,
                    format!("Invalid introspection response: {error}"),
                )
                .await;
            }
        },
        Err(error) if error != "GraphQL request canceled" => {
            emit_error(&events, session_id, error).await;
        }
        Err(_) => {}
    }
}

async fn run_query(
    session_id: SessionId,
    client: reqwest::Client,
    config: GraphqlConnectionConfig,
    cancellation: CancellationToken,
    operation: DynamicGraphqlOperation,
    events: mpsc::Sender<ProtocolEvent>,
) -> Result<(), String> {
    let response = send_request(
        &client,
        &config,
        &operation.query,
        operation.variables,
        operation.operation_name,
        &cancellation,
    )
    .await?;
    events
        .send(ProtocolEvent::ResponseReceived {
            session_id,
            kind: ProtocolKind::Graphql,
            status_code: response.status_code,
            status_text: response.status_text,
            headers: response.headers,
            body: response.body,
            duration_ms: response.duration_ms,
        })
        .await
        .map_err(|_| "GraphQL event consumer closed".to_string())
}

async fn run_subscription(
    session_id: SessionId,
    config: GraphqlConnectionConfig,
    cancellation: CancellationToken,
    query: String,
    variables: serde_json::Value,
    operation_name: Option<String>,
    events: mpsc::Sender<ProtocolEvent>,
) -> Result<(), String> {
    let security = config.security.clone();
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Ok(()),
        _ = security.credentials_invalidated() => Err("Session credentials expired, changed or cleared; authorize and reconnect".into()),
        result = run_subscription_stream(session_id, config, cancellation.clone(), query, variables, operation_name, events) => result,
    }
}

async fn run_subscription_stream(
    session_id: SessionId,
    config: GraphqlConnectionConfig,
    cancellation: CancellationToken,
    query: String,
    variables: serde_json::Value,
    operation_name: Option<String>,
    events: mpsc::Sender<ProtocolEvent>,
) -> Result<(), String> {
    let destination = operation_name
        .clone()
        .unwrap_or_else(|| "subscription".to_string());
    async {
        let request = graphql_subscription_request(&config)?;
        let connection = crate::websocket_security::connect(
            request, &config.security, Duration::from_millis(config.operation_timeout_ms), 16 * 1024 * 1024,
        ).await.map_err(|e| e.user_message())?;
        let builder = GraphqlWsClient::build(connection)
            .payload(graphql_connection_payload(&config))
            .map_err(|error| error.to_string())?;
        let (client, actor) = tokio::select! {
            _ = cancellation.cancelled() => return Ok(()),
            result = tokio::time::timeout(Duration::from_millis(config.operation_timeout_ms), builder.into_future()) => result.map_err(|_| "GraphQL subscription acknowledgement timed out".to_string())?.map_err(|_| "GraphQL subscription initialization failed".to_string())?,
        };
        let actor_task = AbortOnDropHandle::new(tokio::spawn(actor.into_future()));
        let operation = DynamicGraphqlOperation {
            query,
            variables,
            operation_name,
        };
        let mut subscription = match client.subscribe(operation).await {
            Ok(subscription) => subscription,
            Err(error) => {
                client.close(1011, "Subscription setup failed").await;
                let _ = actor_task.await;
                return Err(error.to_string());
            }
        };

        let mut received_errors = false;
        let stream_result = loop {
            tokio::select! {
                _ = cancellation.cancelled() => {
                    let _ = client.stop(subscription.id()).await;
                    client.close(1000, "Subscription canceled").await;
                    let _ = actor_task.await;
                    return Ok(());
                }
                response = subscription.next() => match response {
                    Some(Ok(response)) => {
                        received_errors |= response.get("errors")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|errors| !errors.is_empty());
                        let payload = serde_json::to_vec(&response)
                            .map_err(|error| error.to_string());
                        let payload = match payload {
                            Ok(payload) => payload,
                            Err(error) => break Err(error),
                        };
                        let _ = events.send(ProtocolEvent::MessageReceived {
                            session_id: session_id.clone(),
                            kind: ProtocolKind::Graphql,
                            destination: destination.clone(),
                            payload,
                        }).await;
                    }
                    Some(Err(error)) => break Err(error.to_string()),
                    None if received_errors => break Err(
                        "Received GraphQL errors; inspect the retained subscription messages".into()),
                    None => break Ok(()),
                }
            }
        };

        client.close(1000, "Subscription complete").await;
        let _ = actor_task.await;
        stream_result?;
        let _ = events
            .send(ProtocolEvent::OperationCompleted {
                session_id,
                kind: ProtocolKind::Graphql,
                description: "GraphQL subscription completed".to_string(),
            })
            .await;
        Ok(())
    }
    .await
    .map_err(|error: String| format!("GraphQL subscription failed: {error}"))
}

fn graphql_subscription_request(
    config: &GraphqlConnectionConfig,
) -> Result<async_tungstenite::tungstenite::http::Request<()>, String> {
    let url = graphql_subscription_url(&config.url)?;
    crate::websocket_security::validate(&config.security, url.as_str()).map_err(|e| e.user_message())?;
    if config.connection_init.as_ref().is_some_and(|value| !value.is_object() || value.to_string().len() > 16384) {
        return Err("Connection init must be a JSON object of at most 16384 bytes".into());
    }
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|error| error.to_string())?;
    request.headers_mut().insert(
        "sec-websocket-protocol",
        WsHeaderValue::from_static("graphql-transport-ws"),
    );
    for (name, value) in &config.headers {
        if name.eq_ignore_ascii_case("sec-websocket-protocol") {
            continue;
        }
        let name = WsHeaderName::from_bytes(name.trim().as_bytes())
            .map_err(|error| format!("Invalid GraphQL subscription header name: {error}"))?;
        let value = WsHeaderValue::from_str(value)
            .map_err(|error| format!("Invalid GraphQL subscription header value: {error}"))?;
        request.headers_mut().insert(name, value);
    }
    Ok(request)
}

fn graphql_subscription_url(endpoint: &str) -> Result<Url, String> {
    let mut url = Url::parse(endpoint.trim()).map_err(|error| error.to_string())?;
    let scheme = match url.scheme() {
        "http" => "ws",
        "https" => "wss",
        "ws" | "wss" => return Ok(url),
        scheme => {
            return Err(format!(
                "Unsupported GraphQL subscription URL scheme: {scheme}"
            ))
        }
    };
    url.set_scheme(scheme)
        .map_err(|_| "Could not derive GraphQL subscription URL".to_string())?;
    Ok(url)
}

fn graphql_connection_payload(config: &GraphqlConnectionConfig) -> serde_json::Value {
    config.connection_init.clone().unwrap_or_else(|| serde_json::json!({}))
}

struct GraphqlResponse {
    status_code: u16,
    status_text: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    duration_ms: u32,
}

async fn send_request(
    client: &reqwest::Client,
    config: &GraphqlConnectionConfig,
    query: &str,
    variables: serde_json::Value,
    operation_name: Option<String>,
    cancellation: &CancellationToken,
) -> Result<GraphqlResponse, String> {
    send_request_with_limits(
        client,
        config,
        query,
        variables,
        operation_name,
        cancellation,
        HttpLimits { deadline: Duration::from_millis(config.operation_timeout_ms), ..HttpLimits::default() },
    )
    .await
}

#[derive(Clone, Copy)]
struct HttpLimits {
    deadline: Duration,
    response_bytes: usize,
}

impl Default for HttpLimits {
    fn default() -> Self {
        Self {
            deadline: Duration::from_secs(30),
            response_bytes: 8 * 1024 * 1024,
        }
    }
}

async fn send_request_with_limits(
    client: &reqwest::Client,
    config: &GraphqlConnectionConfig,
    query: &str,
    variables: serde_json::Value,
    operation_name: Option<String>,
    cancellation: &CancellationToken,
    limits: HttpLimits,
) -> Result<GraphqlResponse, String> {
    let work = async {
        config.security.validate_credentials().map_err(|error| error.user_message())?;
        let mut request = client.post(config.url.trim()).json(&serde_json::json!({
            "query": query,
            "variables": variables,
            "operationName": operation_name,
        }));
        for (name, value) in &config.headers {
            request = request.header(name, value);
        }

        let started = Instant::now();
        let mut response = request.send().await.map_err(crate::diagnostics::http_error_message)?;
        let status = response.status();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.to_string(),
                    value.to_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let too_large = || {
            format!(
                "GraphQL response exceeds the {} byte limit",
                limits.response_bytes
            )
        };
        if response
            .content_length()
            .is_some_and(|length| length > limits.response_bytes as u64)
        {
            return Err(too_large());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(crate::diagnostics::http_error_message)? {
            if chunk.len() > limits.response_bytes.saturating_sub(body.len()) {
                return Err(too_large());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(GraphqlResponse {
            status_code: status.as_u16(),
            status_text: status.canonical_reason().unwrap_or_default().to_string(),
            headers,
            body,
            duration_ms: started.elapsed().as_millis().min(u32::MAX as u128) as u32,
        })
    };
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err("GraphQL request canceled".into()),
        result = tokio::time::timeout(limits.deadline, work) => result.unwrap_or_else(|_| Err("GraphQL request timed out".into())),
    }
}

async fn emit_error(events: &mpsc::Sender<ProtocolEvent>, session_id: SessionId, message: String) {
    let _ = events
        .send(ProtocolEvent::Error {
            session_id: Some(session_id),
            kind: Some(ProtocolKind::Graphql),
            message,
            affects_connection: false,
            will_retry: false,
        })
        .await;
}
