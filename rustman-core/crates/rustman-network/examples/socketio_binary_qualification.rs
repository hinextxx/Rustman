//! Standalone loopback qualification of unchanged sioc/socketioxide binary APIs.
use axum::{Router, body::Bytes};
use serde_json::{Value, json};
use sioc::{
    binary::AttachmentsBuilder,
    client::{ClientBuilder, Emit},
    error::PayloadError,
    marker::{HasAck, HasBinary},
    packet::{Directive, DynAck, Signal},
    prelude::TransportStrategy,
};
use socketioxide::{
    SocketIo,
    extract::{AckSender, Data, SocketRef},
};
use tokio::{
    net::TcpListener,
    sync::oneshot,
    time::{Duration, timeout},
};

struct BinaryEvent(Vec<Vec<u8>>);
impl Emit<HasAck<()>, HasBinary> for BinaryEvent {
    type Output = oneshot::Receiver<DynAck>;
    fn prepare(self) -> Result<(Directive, Self::Output), PayloadError> {
        let mut builder = AttachmentsBuilder::new();
        let slots: Vec<_> = self
            .0
            .into_iter()
            .map(|bytes| builder.attach(bytes.into()))
            .collect();
        let payload =
            serde_json::to_string(&json!(["attachments", {"note":"fixture"}, slots])).unwrap();
        let (tx, rx) = oneshot::channel();
        Ok((
            Directive::Event {
                payload: payload.into(),
                tx: Some(tx),
                attachments: Some(builder.finish()),
            },
            rx,
        ))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    rustman_network::install_tls_provider();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (layer, io) = SocketIo::new_layer();
    io.ns("/", |socket: SocketRef| {
        socket.on(
            "attachments",
            |socket: SocketRef, Data::<(Value, Vec<Bytes>)>(data), ack: AckSender| {
                socket.emit("attachments", &data).unwrap();
                ack.send(&data).unwrap();
            },
        );
    });
    let server =
        tokio::spawn(async move { axum::serve(listener, Router::new().layer(layer)).await });
    let client = ClientBuilder::new(url::Url::parse(&format!("http://{address}"))?)
        .transport(TransportStrategy::WebSocket)
        .open()?;
    let (sender, mut receiver) = client.connect("/").await?;
    assert!(matches!(
        timeout(Duration::from_secs(5), receiver.recv()).await?,
        Some(Signal::Connect(_))
    ));
    for attachments in [
        vec![vec![0, 255, 65, 10]],
        vec![vec![0, 255], Vec::new(), vec![65, 66, 67]],
    ] {
        let ack = sender.emit(BinaryEvent(attachments.clone())).await?;
        let event = timeout(Duration::from_secs(5), receiver.recv())
            .await?
            .ok_or("No echo")?;
        let Signal::Event(event) = event else {
            return Err("Expected binary event".into());
        };
        let received: Vec<Vec<u8>> = event
            .attachments
            .unwrap_or_default()
            .into_iter()
            .map(|v| v.to_vec())
            .collect();
        assert_eq!(received, attachments);
        let ack = timeout(Duration::from_secs(5), ack).await??;
        let received: Vec<Vec<u8>> = ack
            .attachments
            .unwrap_or_default()
            .into_iter()
            .map(|v| v.to_vec())
            .collect();
        assert_eq!(received, attachments);
        println!(
            "PASS: {} attachment(s), ordered exact bytes, binary echo and binary ACK",
            attachments.len()
        );
    }
    sender.disconnect().await;
    drop(sender);
    drop(receiver);
    drop(client);
    qualify_adapter(address).await?;
    io.close().await;
    server.abort();
    let _ = server.await;
    Ok(())
}

async fn qualify_adapter(address: std::net::SocketAddr) -> Result<(), Box<dyn std::error::Error>> {
    use rustman_protocol_api::{
        ConnectionState, ProtocolAdapter, ProtocolConfig, ProtocolEvent, ProtocolOperation,
        SessionId, SocketIoConnectionConfig,
    };
    let mut adapter = rustman_network::SocketIoAdapter::default();
    let id = SessionId::new("socketio-binary-qualification")?;
    let (events, mut incoming) = tokio::sync::mpsc::channel(64);
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::SocketIo(SocketIoConnectionConfig {
                url: format!("http://{address}"),
                path: "/socket.io".into(),
                auth: None,
                headers: Vec::new(),
                security: Default::default(),
            }),
            events.clone(),
        )
        .await?;
    timeout(Duration::from_secs(5), async {
        loop {
            if matches!(
                incoming.recv().await,
                Some(ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                })
            ) {
                break;
            }
        }
    })
    .await?;
    for ack_timeout_ms in [None, Some(5000)] {
        let expected = vec![vec![0, 255, 65, 10], Vec::new(), vec![66, 67]];
        adapter
            .execute(
                &id,
                ProtocolOperation::SocketIoEmitBinary {
                    event: "attachments".into(),
                    payload: json!({"note":"adapter"}),
                    attachments: expected.clone(),
                    ack_timeout_ms,
                },
                events.clone(),
            )
            .await?;
        let count = if ack_timeout_ms.is_some() { 2 } else { 1 };
        timeout(Duration::from_secs(5), async {
            let mut received = 0;
            while received < count {
                if let Some(ProtocolEvent::SocketIoMessageReceived { attachments, .. }) =
                    incoming.recv().await
                {
                    assert_eq!(attachments, expected);
                    received += 1;
                }
            }
        })
        .await?;
        println!(
            "PASS: Rustman adapter exact multi-attachment bytes, ACK={}",
            ack_timeout_ms.is_some()
        );
    }
    adapter.disconnect(&id, events).await?;
    Ok(())
}
