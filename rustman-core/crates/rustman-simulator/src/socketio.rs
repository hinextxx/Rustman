use std::net::SocketAddr;

use axum::Router;
use axum::routing::get;
use rustman_simulator_api::{
    SimulatorEndpoint, SimulatorError, SocketIoServerConfig, TrafficDirection,
};
use serde_json::Value;
use socketioxide::SocketIo;
use socketioxide::extract::{AckSender, Data, SocketRef, TryData};
use socketioxide::handler::ConnectHandler;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::process::ServerProcess;
use crate::telemetry::Telemetry;

pub(crate) struct ManualEvents { io: SocketIo, namespace: String }
impl ManualEvents {
    pub fn receivers(&self) -> usize { self.io.of(&self.namespace).map_or(0, |ns| ns.sockets().len()) }
    pub fn peer_ids(&self) -> (Vec<String>, usize) {
        let mut peers = self.io.of(&self.namespace).map_or_else(Vec::new, |ns| ns.sockets().into_iter().map(|socket|socket.id.to_string()).collect::<Vec<_>>());
        let total = peers.len(); peers.sort(); peers.truncate(rustman_simulator_api::MAX_LIVE_PEER_SELECTION);
        (peers,total)
    }
    pub fn send(&self, event: rustman_simulator_api::LiveServiceEvent) -> Result<usize, SimulatorError> {
        self.send_to(event, &rustman_simulator_api::LiveEventTarget::All)
    }
    pub fn send_to(&self, event: rustman_simulator_api::LiveServiceEvent, target: &rustman_simulator_api::LiveEventTarget) -> Result<usize, SimulatorError> {
        target.validate()?;
        event.validate(rustman_simulator_api::SimulatorKind::SocketIo)?;
        let rustman_simulator_api::LiveServiceEvent::SocketIo { message, event, attachments } = event else {
            return Err(SimulatorError::InvalidConfiguration("Expected a Socket.IO event".into()));
        };
        let payload: Value = serde_json::from_str(&message).map_err(|_| SimulatorError::InvalidConfiguration("Invalid Socket.IO event JSON".into()))?;
        let attachments: Vec<axum::body::Bytes> = attachments.into_iter().map(Into::into).collect();
        let sockets = self.io.of(&self.namespace).ok_or_else(|| SimulatorError::Runtime("Namespace retired".into()))?.sockets();
        let sockets = sockets.into_iter().filter(|socket| target.includes(&socket.id.to_string())).collect::<Vec<_>>();
        if sockets.is_empty() || target.selected_count().is_some_and(|n| n != sockets.len()) {
            return Err(SimulatorError::Runtime("Selected Socket.IO peer is unavailable; nothing queued. Refresh peers; no broadcast fallback.".into()));
        }
        let mut queued = 0;
        let count = sockets.len();
        for socket in sockets {
            let result = if attachments.is_empty() { socket.emit(&event, &payload) }
                else { socket.emit(&event, &(&payload, &attachments)) };
            if result.is_ok() { queued += 1; }
        }
        if queued != count { return Err(SimulatorError::Runtime(format!("Partial queue result: {queued}/{count}; not delivery confirmation. No retry."))); }
        Ok(queued)
    }
}

pub(crate) async fn spawn(
    bind: SocketAddr,
    config: SocketIoServerConfig,
    cancellation: CancellationToken,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    config.validate()?;
    let tls = match &config.tls {
        Some(files) => Some(crate::http_tls::config(files).await?),
        None => None,
    };
    let secure = tls.is_some();
    let listener = TcpListener::bind(bind)
        .await
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let bound_address = listener
        .local_addr()
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let (layer, io) = SocketIo::new_layer();
    let mut namespaces = vec!["/".to_string()];
    if config.namespace != "/" {
        namespaces.push(config.namespace.clone());
    }
    for namespace in namespaces {
        let telemetry = telemetry.clone();
        let config = config.clone();
        let token = config.namespace_token.clone();
        io.ns(
            namespace,
            (move |socket: SocketRef| {
                configure_socket(socket, telemetry.clone(), config.clone());
            })
            .with(move |TryData(payload): TryData<Value>| {
                let token = token.clone();
                async move {
                    if token.is_empty()
                        || payload.is_ok_and(|payload| {
                            payload.get("token").and_then(Value::as_str) == Some(token.as_str())
                        })
                    {
                        Ok(())
                    } else {
                        Err(std::io::Error::other("Namespace authentication required"))
                    }
                }
            }),
        );
    }
    let key = config.required_api_key.clone();
    let router = Router::new()
        .route("/", get(|| async { "Rustman Socket.IO simulator" }))
        .layer(layer)
        .layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let key = key.clone();
                async move {
                    if !key.is_empty()
                        && request
                            .headers()
                            .get("x-api-key")
                            .is_none_or(|value| value != key.as_str())
                    {
                        return axum::response::IntoResponse::into_response(
                            axum::http::StatusCode::UNAUTHORIZED,
                        );
                    }
                    next.run(request).await
                }
            },
        ));
    let manual = ManualEvents { io: io.clone(), namespace: config.namespace.clone() };
    let task_cancellation = cancellation.clone();
    let task = tokio::spawn(async move {
        let closer = io.clone();
        let closed = task_cancellation.clone();
        let cleanup = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            closed.cancelled().await;
            closer.close().await;
        }));
        let result = match tls {
            Some(tls) => crate::http_tls::serve(listener, router, tls, task_cancellation).await,
            None => axum::serve(listener, router)
                .with_graceful_shutdown(task_cancellation.cancelled_owned())
                .await
                .map_err(|_| SimulatorError::Runtime("Socket.IO listener failed".into())),
        };
        io.close().await;
        drop(cleanup);
        result
    });
    let base = format!(
        "{}://{bound_address}",
        if secure { "https" } else { "http" }
    );
    let mut process = ServerProcess::task(
        bound_address,
        vec![
            SimulatorEndpoint {
                name: "Socket.IO endpoint".into(),
                uri: base.clone(),
            },
            SimulatorEndpoint {
                name: "Rustman namespace".into(),
                uri: format!("{base}{}", config.namespace),
            },
        ],
        task,
        cancellation,
    );
    process.socketio_events = Some(manual);
    Ok(process)
}

fn configure_socket(socket: SocketRef, telemetry: Telemetry, config: SocketIoServerConfig) {
    telemetry.record(
        TrafficDirection::System,
        format!("Socket.IO client connected to {}", socket.ns()),
    );
    register_echo(&socket, config.echo_event.clone(), telemetry.clone());
    register_binary_echo(&socket, format!("{}.binary", config.echo_event), telemetry.clone());
    register_attachments(&socket, format!("{}.attachments", config.echo_event), false, telemetry.clone());
    register_attachments(&socket, format!("{}.attachments", config.ack_event), true, telemetry.clone());
    if config.echo_event != "message" {
        register_echo(&socket, "message".into(), telemetry.clone());
    }
    socket.on(
        config.ack_event,
        move |Data::<Value>(payload), ack: AckSender| {
            telemetry.record(
                TrafficDirection::ClientToServer,
                "Socket.IO message-with-ack received",
            );
            if ack.send(&payload).is_ok() {
                telemetry.record(TrafficDirection::ServerToClient, "Socket.IO ack sent");
            }
        },
    );
}

fn register_echo(socket: &SocketRef, event: String, telemetry: Telemetry) {
    socket.on(
        event.clone(),
        move |socket: SocketRef, Data::<Value>(payload)| {
            telemetry.record(
                TrafficDirection::ClientToServer,
                format!("Socket.IO {event} event received"),
            );
            if socket.emit(&event, &payload).is_ok() {
                telemetry.record(
                    TrafficDirection::ServerToClient,
                    format!("Socket.IO {event} event echoed"),
                );
            }
        },
    );
}

// An explicit simulator event accepts a JSON byte array and returns one binary
// attachment using socketioxide's serializer. No client configuration is copied.
fn register_binary_echo(socket: &SocketRef, event: String, telemetry: Telemetry) {
    socket.on(event.clone(), move |socket: SocketRef, Data::<Vec<u8>>(payload)| {
        telemetry.record(TrafficDirection::ClientToServer, format!("Socket.IO {event} byte array received"));
        if socket.emit(&event, &axum::body::Bytes::from(payload)).is_ok() {
            telemetry.record(TrafficDirection::ServerToClient, format!("Socket.IO {event} binary attachment sent"));
        }
    });
}

fn register_attachments(socket: &SocketRef, event: String, acknowledgement: bool, telemetry: Telemetry) {
    socket.on(event.clone(), move |socket: SocketRef, Data::<(Value, Vec<axum::body::Bytes>)>(data), ack: AckSender| {
        if data.1.len() > 8 || data.1.iter().map(|bytes| bytes.len()).sum::<usize>() > 256 * 1024 {
            telemetry.record(TrafficDirection::System, "Socket.IO attachment limit exceeded");
            return;
        }
        telemetry.record(TrafficDirection::ClientToServer, format!("Socket.IO {event}: {} attachment(s)", data.1.len()));
        let sent = if acknowledgement { ack.send(&data).is_ok() } else { socket.emit(&event, &data).is_ok() };
        if sent { telemetry.record(TrafficDirection::ServerToClient, "Socket.IO attachment response sent"); }
    });
}
