//! Thin TLS/WebSocket byte transport. rumqttd remains the MQTT protocol owner.
use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    routing::get,
};
use futures_util::{SinkExt, StreamExt};
use rustman_simulator_api::{MqttServerConfig, MqttServerTransport, SimulatorError};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

pub async fn spawn(
    listener: TcpListener,
    broker: SocketAddr,
    config: &MqttServerConfig,
    stop: CancellationToken,
) -> Result<JoinHandle<Result<(), SimulatorError>>, SimulatorError> {
    config.validate()?;
    if !broker.ip().is_loopback() {
        return Err(SimulatorError::InvalidConfiguration(
            "MQTT transport backend must be loopback".into(),
        ));
    }
    let tls = match &config.tls {
        Some(files) => Some(crate::http_tls::config(files).await?),
        None => None,
    };
    let slots = Arc::new(Semaphore::new(config.max_connections));
    if config.transport == MqttServerTransport::Websocket {
        let limit = config.max_payload_bytes + 1024;
        let cancelled = stop.clone();
        let app = Router::new().route("/mqtt", get(move |upgrade: WebSocketUpgrade| {
            let slots = slots.clone(); let stop = cancelled.clone();
            async move {
                upgrade.protocols(["mqtt"]).max_message_size(limit).max_frame_size(limit).on_upgrade(move |socket| async move {
                    let Ok(_slot) = slots.try_acquire_owned() else { return; };
                    tokio::select! { _ = stop.cancelled() => {}, _ = websocket_bytes(socket, broker) => {} }
                })
            }
        }));
        return Ok(tokio::spawn(async move {
            match tls {
                Some(tls) => crate::http_tls::serve(listener, app, tls, stop).await,
                None => axum::serve(listener, app)
                    .with_graceful_shutdown(stop.cancelled_owned())
                    .await
                    .map_err(|_| SimulatorError::Runtime("MQTT WebSocket listener stopped".into())),
            }
        }));
    }
    let tls = tls.ok_or_else(|| {
        SimulatorError::InvalidConfiguration("Raw MQTT gateway requires TLS".into())
    })?;
    let acceptor = tokio_rustls::TlsAcceptor::from(tls.get_inner());
    Ok(tokio::spawn(async move {
        let mut peers = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                _ = stop.cancelled() => break,
                _ = peers.join_next(), if !peers.is_empty() => {},
                incoming = listener.accept() => {
                    let (socket, _) = incoming.map_err(|_| SimulatorError::Runtime("MQTT TLS listener failed".into()))?;
                    let Ok(slot) = slots.clone().try_acquire_owned() else { continue; };
                    let acceptor = acceptor.clone();
                    peers.spawn(async move {
                        let _slot = slot;
                        let Ok(Ok(mut socket)) = tokio::time::timeout(Duration::from_secs(5), acceptor.accept(socket)).await else { return; };
                        let Ok(Ok(mut backend)) = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(broker)).await else { return; };
                        let _ = tokio::io::copy_bidirectional(&mut socket, &mut backend).await;
                    });
                }
            }
        }
        peers.abort_all();
        while peers.join_next().await.is_some() {}
        Ok(())
    }))
}

async fn websocket_bytes(socket: WebSocket, broker: SocketAddr) {
    let Ok(Ok(backend)) =
        tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(broker)).await
    else {
        return;
    };
    let (mut send, mut receive) = socket.split();
    let (mut reader, mut writer) = backend.into_split();
    let to_broker = async {
        while let Some(Ok(message)) = receive.next().await {
            match message {
                Message::Binary(bytes) => {
                    if writer.write_all(&bytes).await.is_err() {
                        break;
                    }
                }
                Message::Close(_) | Message::Text(_) => break,
                Message::Ping(_) | Message::Pong(_) => {}
            }
        }
    };
    let from_broker = async {
        let mut bytes = vec![0; 16 * 1024];
        while let Ok(length) = reader.read(&mut bytes).await {
            if length == 0
                || send
                    .send(Message::Binary(bytes[..length].to_vec().into()))
                    .await
                    .is_err()
            {
                break;
            }
        }
    };
    tokio::select! { _ = to_broker => {}, _ = from_broker => {} }
}
