use std::net::SocketAddr;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use futures_util::StreamExt;
use rustman_simulator_api::{
    SimulatorEndpoint, SimulatorError, TrafficDirection, WebSocketServerConfig,
};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::process::ServerProcess;
use crate::telemetry::Telemetry;

#[derive(Clone)]
struct WebSocketState {
    live: Option<crate::live_events::LiveEvents>,
    telemetry: Telemetry,
    config: WebSocketServerConfig,
    cancellation: CancellationToken,
}

pub(crate) async fn spawn(
    bind: SocketAddr,
    config: WebSocketServerConfig,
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
    let base = format!("ws://{bound_address}");
    let mut process = ServerProcess::task(
        bound_address,
        vec![
            SimulatorEndpoint { name: "Manual events (Text / Binary)".into(), uri: format!("{base}/ws/live") },
            SimulatorEndpoint {
                name: "Echo".into(),
                uri: format!("{base}/ws/echo"),
            },
            SimulatorEndpoint {
                name: "Server push".into(),
                uri: format!("{base}/ws/push"),
            },
        ],
        task,
        cancellation,
    );
    process.live_events = Some(live);
    Ok(process)
}

pub(crate) fn router(config: WebSocketServerConfig, cancellation: CancellationToken, telemetry: Telemetry) -> Router {
    router_with_live(config, cancellation, telemetry, None)
}

fn router_with_live(config: WebSocketServerConfig, cancellation: CancellationToken, telemetry: Telemetry, live: Option<crate::live_events::LiveEvents>) -> Router {
    Router::new()
        .route("/ws/live", get(live_upgrade))
        .route("/ws/echo", get(echo_upgrade))
        .route("/ws/push", get(push_upgrade))
        .with_state(WebSocketState { live, telemetry, config, cancellation })
}

async fn echo_upgrade(
    websocket: WebSocketUpgrade,
    State(state): State<WebSocketState>,
) -> Response {
    state
        .telemetry
        .record(TrafficDirection::System, "WebSocket echo client connected");
    websocket.on_upgrade(move |socket| async move {
        tokio::select! {
            biased;
            _ = state.cancellation.cancelled() => {}
            _ = echo(socket, state.telemetry) => {}
        }
    })
}

async fn echo(mut socket: WebSocket, telemetry: Telemetry) {
    while let Some(result) = socket.next().await {
        let Ok(message) = result else {
            telemetry.record(TrafficDirection::System, "WebSocket receive failed");
            return;
        };
        let response = match message {
            Message::Text(text) => {
                telemetry.record(
                    TrafficDirection::ClientToServer,
                    format!("text message ({} bytes)", text.len()),
                );
                Message::Text(text)
            }
            Message::Binary(bytes) => {
                telemetry.record(
                    TrafficDirection::ClientToServer,
                    format!("binary message ({} bytes)", bytes.len()),
                );
                Message::Binary(bytes)
            }
            Message::Ping(bytes) => {
                telemetry.record(TrafficDirection::ClientToServer, "ping");
                Message::Pong(bytes)
            }
            Message::Pong(_) => continue,
            Message::Close(_) => {
                telemetry.record(TrafficDirection::System, "WebSocket client closed");
                return;
            }
        };
        telemetry.record(TrafficDirection::ServerToClient, "echoed WebSocket message");
        if socket.send(response).await.is_err() {
            telemetry.record(TrafficDirection::System, "WebSocket send failed");
            return;
        }
    }
    telemetry.record(TrafficDirection::System, "WebSocket client disconnected");
}

async fn push_upgrade(
    websocket: WebSocketUpgrade,
    State(state): State<WebSocketState>,
) -> Response {
    websocket.on_upgrade(move |socket| async move {
        tokio::select! {
            biased;
            _ = state.cancellation.cancelled() => {}
            _ = push(socket, state.telemetry, state.config) => {}
        }
    })
}

async fn push(mut socket: WebSocket, telemetry: Telemetry, config: WebSocketServerConfig) {
    telemetry.record(TrafficDirection::System, "WebSocket push client connected");
    for sequence in 1..=config.count {
        let payload = format!("{} {sequence}", config.message);
        if socket.send(Message::Text(payload.into())).await.is_err() {
            return;
        }
        telemetry.record(
            TrafficDirection::ServerToClient,
            format!("pushed WebSocket event {sequence}"),
        );
        tokio::time::sleep(Duration::from_millis(config.interval_ms)).await;
    }
    let _ = socket.send(Message::Close(None)).await;
}

async fn live_upgrade(websocket: WebSocketUpgrade, State(state): State<WebSocketState>) -> Response {
    use axum::response::IntoResponse as _;
    let Some(live) = &state.live else { return axum::http::StatusCode::NOT_IMPLEMENTED.into_response() };
    let Ok(mut events) = live.subscribe() else { return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response(); };
    websocket.on_upgrade(move |mut socket| async move {
        state.telemetry.record(TrafficDirection::System, "Manual WebSocket client connected");
        loop {
            let event = tokio::select! {
                biased;
                () = state.cancellation.cancelled() => break,
                incoming = socket.next() => {
                    match incoming {
                        None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                        _ => continue,
                    }
                },
                event = events.recv() => match event {
                    Ok(event) => event,
                    Err(_) => { state.telemetry.record(TrafficDirection::System, "Manual WebSocket queue lost or closed; client disconnected"); break; },
                },
            };
            let rustman_simulator_api::LiveServiceEvent::WebSocket { payload } = event else { break; };
            let (message, bytes) = match payload {
                rustman_simulator_api::WebSocketServicePayload::Text { content } => {
                    let len = content.len(); (Message::Text(content.into()), len)
                },
                rustman_simulator_api::WebSocketServicePayload::Binary { bytes } => {
                    let len = bytes.len(); (Message::Binary(bytes.into()), len)
                },
            };
            let result = tokio::select! {
                () = state.cancellation.cancelled() => break,
                result = tokio::time::timeout(Duration::from_secs(5), socket.send(message)) => result,
            };
            if !matches!(result, Ok(Ok(()))) { break; }
            state.telemetry.record(TrafficDirection::ServerToClient, format!("Manual WebSocket payload ({bytes} B) submitted to socket; not peer receipt"));
        }
        state.telemetry.record(TrafficDirection::System, "Manual WebSocket client disconnected");
    })
}
