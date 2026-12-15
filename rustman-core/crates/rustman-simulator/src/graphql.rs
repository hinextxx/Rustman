use std::net::SocketAddr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_graphql::{Context, Object, Result, Schema, SimpleObject, Subscription};
use async_graphql_axum::{GraphQL, GraphQLProtocol, GraphQLWebSocket};
use axum::extract::WebSocketUpgrade;
use axum::routing::post_service;
use axum::Router;
use futures_util::stream::{self, Stream};
use rustman_simulator_api::{
    GraphqlServerConfig, SimulatorEndpoint, SimulatorError, TrafficDirection,
};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::process::ServerProcess;
use crate::telemetry::Telemetry;

type SimulatorSchema = Schema<QueryRoot, MutationRoot, SubscriptionRoot>;

#[derive(Default)]
struct Counter(AtomicI32);

struct QueryRoot;

#[Object]
impl QueryRoot {
    async fn hello(&self, context: &Context<'_>, name: Option<String>) -> String {
        format!(
            "Hello, {}!",
            name.as_deref()
                .unwrap_or(&context.data_unchecked::<GraphqlServerConfig>().default_name)
        )
    }

    async fn counter(&self, context: &Context<'_>) -> i32 {
        context
            .data_unchecked::<Arc<Counter>>()
            .0
            .load(Ordering::Relaxed)
    }

    async fn error(&self, context: &Context<'_>) -> Option<Result<String>> {
        // Let upstream Option resolution retain sibling data when the inner field fails.
        Some(Err(context.data_unchecked::<GraphqlServerConfig>().error_message.clone().into()))
    }
}

struct MutationRoot;

#[Object]
impl MutationRoot {
    async fn set_counter(&self, context: &Context<'_>, value: i32) -> i32 {
        context
            .data_unchecked::<Arc<Counter>>()
            .0
            .store(value, Ordering::Relaxed);
        value
    }
}

#[derive(SimpleObject)]
struct Tick {
    sequence: i32,
    message: String,
}

struct SubscriptionRoot;

#[Subscription]
impl SubscriptionRoot {
    async fn ticks(
        &self,
        context: &Context<'_>,
        count: Option<i32>,
        #[graphql(name = "intervalMs")] interval_ms: Option<u64>,
    ) -> impl Stream<Item = Tick> {
        let config = context.data_unchecked::<GraphqlServerConfig>();
        let count = count.unwrap_or(config.count as i32).clamp(1, 100);
        let interval =
            Duration::from_millis(interval_ms.unwrap_or(config.interval_ms).clamp(10, 10_000));
        let message = config.tick_message.clone();
        stream::unfold(1, move |sequence| {
            let message = message.clone();
            async move {
            if sequence > count {
                return None;
            }
            tokio::time::sleep(interval).await;
            Some((
                Tick {
                    sequence,
                    message: format!("{message} {sequence}"),
                },
                sequence + 1,
            ))
        }})
    }
}

pub(crate) fn streaming_router(cancellation: CancellationToken, telemetry: Telemetry, tenant: String) -> Router {
    graphql_router(schema(Default::default()).0, telemetry, cancellation, tenant)
}

fn schema(config: GraphqlServerConfig) -> (SimulatorSchema, Arc<Counter>) {
    let counter = Arc::new(Counter(AtomicI32::new(config.initial_counter)));
    let schema = Schema::build(QueryRoot, MutationRoot, SubscriptionRoot)
        .data(counter.clone())
        .data(config)
        .finish();
    (schema, counter)
}

pub(crate) async fn spawn(
    bind: SocketAddr,
    config: GraphqlServerConfig,
    cancellation: CancellationToken,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    let listener = TcpListener::bind(bind)
        .await
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let bound_address = listener
        .local_addr()
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let initial_counter = config.initial_counter;
    let (schema, counter) = schema(config);
    let router = graphql_router(schema, telemetry, cancellation.clone(), String::new());
    let task_cancellation = cancellation.clone();
    let task = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(task_cancellation.cancelled_owned())
            .await
            .map_err(|error| SimulatorError::Runtime(error.to_string()))
    });
    let endpoint = format!("http://{bound_address}/graphql");
    Ok(ServerProcess::task(
        bound_address,
        vec![SimulatorEndpoint {
            name: "GraphQL endpoint".into(),
            uri: endpoint,
        }],
        task,
        cancellation,
    ).with_reset(move || {
        counter.0.store(initial_counter, Ordering::Relaxed);
        Ok(())
    }))
}

fn graphql_router(
    schema: SimulatorSchema,
    telemetry: Telemetry,
    cancellation: CancellationToken,
    tenant: String,
) -> Router {
    let request_telemetry = telemetry.clone();
    let response_telemetry = telemetry;
    Router::new()
        .route(
            "/graphql",
            post_service(GraphQL::new(schema.clone()))
                .get(move |protocol: GraphQLProtocol, upgrade: WebSocketUpgrade| {
                    let tenant = tenant.clone();
                    let schema = schema.clone();
                    let cancellation = cancellation.clone();
                    async move {
                        upgrade.protocols(async_graphql::http::ALL_WEBSOCKET_PROTOCOLS)
                            .on_upgrade(move |socket| async move {
                                tokio::select! {
                                    biased;
                                    _ = cancellation.cancelled() => {}
                                    _ = GraphQLWebSocket::new(socket, schema, protocol).on_connection_init(move |payload| async move {
                                        if !tenant.is_empty() && payload.get("tenant").and_then(serde_json::Value::as_str) != Some(tenant.as_str()) {
                                            return Err(async_graphql::Error::new("Subscription tenant is required"));
                                        }
                                        Ok(async_graphql::Data::default())
                                    }).serve() => {}
                                }
                            })
                    }
                }),
        )
        .layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let request_telemetry = request_telemetry.clone();
                let response_telemetry = response_telemetry.clone();
                async move {
                    request_telemetry.record(
                        TrafficDirection::ClientToServer,
                        format!("{} GraphQL request", request.method()),
                    );
                    let response = next.run(request).await;
                    response_telemetry.record(
                        TrafficDirection::ServerToClient,
                        format!("{} GraphQL response", response.status()),
                    );
                    response
                }
            },
        ))
}
