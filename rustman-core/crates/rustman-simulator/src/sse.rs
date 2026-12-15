use std::convert::Infallible;
use std::net::SocketAddr;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures_util::{stream, StreamExt};
use rustman_simulator_api::{SimulatorEndpoint, SimulatorError, SseServerConfig, TrafficDirection};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::process::ServerProcess;
use crate::telemetry::Telemetry;

const MAX_EVENTS: u64 = 100;
const MAX_INTERVAL_MS: u64 = 10_000;

#[derive(Clone)]
struct SseState {
    live: Option<crate::live_events::LiveEvents>,
    telemetry: Telemetry,
    config: SseServerConfig,
    cancellation: CancellationToken,
}

#[derive(Deserialize)]
struct EventOptions {
    count: Option<u64>,
    interval_ms: Option<u64>,
    event: Option<String>,
}

pub(crate) async fn spawn(
    bind: SocketAddr,
    config: SseServerConfig,
    cancellation: CancellationToken,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    let listener = TcpListener::bind(bind)
        .await
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let bound_address = listener
        .local_addr()
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let live = crate::live_events::LiveEvents::default();
    let router = router_with_live(config, cancellation.clone(), telemetry, Some(live.clone()));
    let task_cancellation = cancellation.clone();
    let task = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(task_cancellation.cancelled_owned())
            .await
            .map_err(|error| SimulatorError::Runtime(error.to_string()))
    });
    let base = format!("http://{bound_address}");
    let mut process = ServerProcess::task(
        bound_address,
        vec![SimulatorEndpoint { name: "Manual events (no replay)".into(), uri: format!("{base}/sse/live") }, SimulatorEndpoint {
            name: "Event stream".into(),
            uri: format!("{base}/sse/events"),
        }],
        task,
        cancellation,
    );
    process.live_events = Some(live);
    Ok(process)
}

pub(crate) fn router(config: SseServerConfig, cancellation: CancellationToken, telemetry: Telemetry) -> Router {
    router_with_live(config, cancellation, telemetry, None)
}

fn router_with_live(config: SseServerConfig, cancellation: CancellationToken, telemetry: Telemetry, live: Option<crate::live_events::LiveEvents>) -> Router {
     Router::new().route("/sse/live", get(live_events))
        .route("/health", get(health))
        .route("/sse/events", get(events))
        .with_state(SseState {
            live,
            telemetry,
            config,
            cancellation: cancellation.clone(),
        })
}

async fn health() -> &'static str {
    "ready"
}

async fn events(
    State(state): State<SseState>,
    Query(options): Query<EventOptions>,
    headers: HeaderMap,
) -> Response {
    if !state.config.required_authorization.is_empty()
        && headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            != Some(state.config.required_authorization.as_str())
    {
        state
            .telemetry
            .record(TrafficDirection::System, "SSE authorization rejected");
        return (StatusCode::UNAUTHORIZED, "SSE authorization required").into_response();
    }
    let count = options.count.unwrap_or(u64::from(state.config.count));
    let interval_ms = options.interval_ms.unwrap_or(state.config.interval_ms);
    let event_name = options.event.unwrap_or(state.config.event);
    if count == 0
        || count > MAX_EVENTS
        || interval_ms > MAX_INTERVAL_MS
        || event_name.trim().is_empty()
        || event_name.len() > 64
        || event_name.chars().any(char::is_control)
    {
        return (StatusCode::BAD_REQUEST, "Invalid SSE event options").into_response();
    }
    let last_event_id = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_default();
    state.telemetry.record(
        TrafficDirection::ClientToServer,
        format!("SSE stream requested after event {last_event_id}"),
    );
    let telemetry = state.telemetry;
    let message = state.config.message;
    let interval = Duration::from_millis(interval_ms);
    let stream = stream::unfold(0, move |offset| {
        let telemetry = telemetry.clone();
        let event_name = event_name.clone();
        let message = message.clone();
        async move {
            if offset >= count {
                return None;
            }
            if !interval.is_zero() {
                tokio::time::sleep(interval).await;
            }
            let id = last_event_id.checked_add(offset)?.checked_add(1)?;
            telemetry.record(TrafficDirection::ServerToClient, format!("SSE event {id}"));
            let event = Event::default()
                .id(id.to_string())
                .event(event_name)
                .retry(Duration::from_secs(1))
                .data(format!("{message} {id}\nsequence={id}"));
            Some((Ok::<_, Infallible>(event), offset + 1))
        }
    });
    Sse::new(stream.take_until(state.cancellation.cancelled_owned()))
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(5))
                .text("rustman-keep-alive"),
        )
        .into_response()
}

async fn live_events(State(state): State<SseState>, headers: HeaderMap) -> Response {
    if !state.config.required_authorization.is_empty()
        && headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(state.config.required_authorization.as_str())
    { return (StatusCode::UNAUTHORIZED, "SSE authorization required").into_response(); }
    let Some(live) = state.live else { return StatusCode::NOT_IMPLEMENTED.into_response() };
    let Ok(events) = live.subscribe() else { return StatusCode::SERVICE_UNAVAILABLE.into_response(); };
    state.telemetry.record(TrafficDirection::System, "Manual SSE client connected; Last-Event-ID does not replay events");
    let events = stream::unfold((events, state.telemetry), |(mut events, telemetry)| async move {
        match events.recv().await {
            Ok(event) => {
                let rustman_simulator_api::LiveServiceEvent::Sse { message, event, id } = event else { return None; };
                telemetry.record(TrafficDirection::ServerToClient, "Manual SSE event yielded; not a delivery acknowledgment");
                Some((Ok::<_, Infallible>(Event::default().event(event).id(id).data(message)), (events, telemetry)))
            },
            Err(_) => { telemetry.record(TrafficDirection::System, "Manual SSE queue lost or closed; stream ended"); None },
        }
    });
    Sse::new(events.take_until(state.cancellation.cancelled_owned()))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(5))).into_response()
}
