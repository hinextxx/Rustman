use std::{net::SocketAddr, time::Duration};

use rustman_simulator_api::{
    SimulatorEndpoint, SimulatorError, SimulatorKind, SocketResponseMode, SocketServerConfig,
    TrafficDirection,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

use crate::{process::ServerProcess, telemetry::Telemetry};

pub(crate) async fn spawn(
    kind: SimulatorKind,
    bind: SocketAddr,
    config: SocketServerConfig,
    cancellation: CancellationToken,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    config.validate_for(kind)?;
    let acceptor = match &config.tls {
        Some(files) => Some(tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(crate::http_tls::server_config(files).await?))),
        None => None,
    };
    let secure = acceptor.is_some();
    let mode = config.mode()?;
    let fixed = config.fixed_response()?;
    let stop = cancellation.clone();
    let (bound, task) = if kind == SimulatorKind::Tcp {
        let listener = TcpListener::bind(bind)
            .await
            .map_err(|e| SimulatorError::Bind(e.to_string()))?;
        let bound = listener
            .local_addr()
            .map_err(|e| SimulatorError::Bind(e.to_string()))?;
        let task = tokio::spawn(async move {
            let mut clients = JoinSet::new();
            let mut peers = std::collections::BTreeSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => break,
                    Some(result) = clients.join_next(), if !clients.is_empty() => {
                        if let Ok(peer) = result { peers.remove(&peer); }
                        telemetry.peers(peers.iter().copied().collect());
                    },
                    result = listener.accept() => {
                        let (socket, peer) = result.map_err(|e| SimulatorError::Runtime(e.to_string()))?;
                        if clients.len() >= config.max_connections {
                            telemetry.record(TrafficDirection::System, format!("Rejected {peer}: connection limit"));
                            continue;
                        }
                        peers.insert(peer);
                        telemetry.peers(peers.iter().copied().collect());
                        let acceptor = acceptor.clone();
                        let config = config.clone();
                        let fixed = fixed.clone();
                        let telemetry = telemetry.clone();
                        let stop = stop.clone();
                        clients.spawn(async move {
                            telemetry.record(TrafficDirection::System, format!("TCP connected: {peer}"));
                            tokio::select! {
                                biased;
                                _ = stop.cancelled() => {},
                                result = async {
                                    if let Some(acceptor) = acceptor {
                                        let socket = tokio::time::timeout(Duration::from_secs(3), acceptor.accept(socket)).await??;
                                        telemetry.record(TrafficDirection::System, format!("TCP TLS handshake completed: {peer}"));
                                        tcp_client(socket, peer, config, mode, fixed, &telemetry).await
                                    } else { tcp_client(socket, peer, config, mode, fixed, &telemetry).await }
                                } => {
                                    if let Err(error) = result { telemetry.record(TrafficDirection::System, format!("TCP {peer}: {error}")); }
                                }
                            }
                            telemetry.record(TrafficDirection::System, format!("TCP disconnected: {peer}"));
                            peer
                        });
                    }
                }
            }
            telemetry.peers(Vec::new());
            clients.abort_all();
            while clients.join_next().await.is_some() {}
            Ok(())
        });
        (bound, task)
    } else {
        let socket = UdpSocket::bind(bind)
            .await
            .map_err(|e| SimulatorError::Bind(e.to_string()))?;
        let bound = socket
            .local_addr()
            .map_err(|e| SimulatorError::Bind(e.to_string()))?;
        let task = tokio::spawn(async move {
            let work = async {
                let mut bytes = vec![0; 65_535];
                loop {
                    let (count, peer) = socket.recv_from(&mut bytes).await?;
                    telemetry.record(
                        TrafficDirection::ClientToServer,
                        format!("UDP {peer}: {count} bytes"),
                    );
                    tokio::time::sleep(Duration::from_millis(config.delay_ms)).await;
                    let response = match mode {
                        SocketResponseMode::Echo => &bytes[..count],
                        SocketResponseMode::Fixed => &fixed,
                        SocketResponseMode::NoResponse => {
                            telemetry.record(
                                TrafficDirection::System,
                                format!("UDP {peer}: reply suppressed by profile"),
                            );
                            continue;
                        }
                        SocketResponseMode::CloseAfterRead => {
                            unreachable!("validated TCP-only action")
                        }
                    };
                    if let Err(error) = socket.send_to(response, peer).await {
                        telemetry.record(
                            TrafficDirection::System,
                            format!("UDP reply to {peer} failed: {error}"),
                        );
                        continue;
                    }
                    telemetry.record(
                        TrafficDirection::ServerToClient,
                        format!("UDP {peer}: {} bytes", response.len()),
                    );
                }
                #[allow(unreachable_code)]
                Ok::<(), std::io::Error>(())
            };
            tokio::select! {
                biased;
                _ = stop.cancelled() => Ok(()),
                result = work => result.map_err(|e| SimulatorError::Runtime(e.to_string())),
            }
        });
        (bound, task)
    };
    Ok(ServerProcess::task(
        bound,
        vec![SimulatorEndpoint {
            name: "Socket endpoint".into(),
            uri: if secure { format!("tcps://{bound}") } else { bound.to_string() },
        }],
        task,
        cancellation,
    ))
}

async fn tcp_client<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: S,
    peer: SocketAddr,
    config: SocketServerConfig,
    mode: SocketResponseMode,
    fixed: Vec<u8>,
    telemetry: &Telemetry,
) -> std::io::Result<()> {
    let mut bytes = vec![0; 16 * 1024];
    loop {
        let count = socket.read(&mut bytes).await?;
        if count == 0 {
            return Ok(());
        }
        telemetry.record(
            TrafficDirection::ClientToServer,
            format!("TCP fragment from {peer}: {count} bytes"),
        );
        tokio::time::sleep(Duration::from_millis(config.delay_ms)).await;
        let response = match mode {
            SocketResponseMode::Echo => &bytes[..count],
            SocketResponseMode::Fixed => &fixed,
            SocketResponseMode::NoResponse => {
                telemetry.record(
                    TrafficDirection::System,
                    format!("TCP {peer}: reply suppressed by profile"),
                );
                continue;
            }
            SocketResponseMode::CloseAfterRead => {
                // Write-half shutdown is explicit; do not promise a packet-level RST.
                socket.shutdown().await?;
                telemetry.record(
                    TrafficDirection::System,
                    format!("TCP {peer}: closed after received fragment by profile"),
                );
                return Ok(());
            }
        };
        tokio::time::timeout(Duration::from_secs(30), socket.write_all(response)).await??;
        telemetry.record(
            TrafficDirection::ServerToClient,
            format!("TCP {peer}: {} bytes", response.len()),
        );
    }
}
