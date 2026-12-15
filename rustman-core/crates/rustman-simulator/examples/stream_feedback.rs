//! Production adapter/service acceptance of transport versus peer confirmation.
use rustman_network::{SocketIoAdapter, WebSocketAdapter};
use rustman_protocol_api::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::time::Duration;
use tokio::sync::mpsc;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

async fn next(rx: &mut mpsc::Receiver<ProtocolEvent>) -> Result<ProtocolEvent> {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await?
        .ok_or_else(|| "Missing protocol event".into())
}
async fn connected(rx: &mut mpsc::Receiver<ProtocolEvent>) -> Result<()> {
    loop {
        match next(rx).await? {
            ProtocolEvent::ConnectionStateChanged {
                state: ConnectionState::Connected,
                ..
            } => return Ok(()),
            ProtocolEvent::Error { message, .. } => return Err(message.into()),
            _ => {}
        }
    }
}
async fn qualify() -> Result<()> {
    let manager = SimulatorManager::default();
    let SimulatorResult::Started(ws) = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(SimulatorKind::WebSocket),
        })
        .await?
    else {
        return Err("Missing WS service".into());
    };
    let mut adapter = WebSocketAdapter::default();
    let id = SessionId::new("feedback-websocket")?;
    let (tx, mut rx) = mpsc::channel(128);
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::WebSocket(WebSocketConnectionConfig {
                security: Default::default(),
                url: format!("ws://{}/ws/echo", ws.bound_address),
                headers: Vec::new(),
                subprotocols: Vec::new(),
                timeout_ms: 2000,
                accept_invalid_certificates: false,
                accept_invalid_hostnames: false,
                max_message_bytes: 65536,
            }),
            tx.clone(),
        )
        .await?;
    connected(&mut rx).await?;
    adapter
        .execute(
            &id,
            ProtocolOperation::WebSocketSend {
                message: WebSocketMessage::Text("explicit-send".into()),
            },
            tx.clone(),
        )
        .await?;
    // execute success only confirms a transport send. An echo is a separate event.
    loop {
        match next(&mut rx).await? {
            ProtocolEvent::MessageReceived { payload, .. } => {
                assert_eq!(payload, b"explicit-send");
                break;
            }
            ProtocolEvent::Error { message, .. } => return Err(message.into()),
            _ => {}
        }
    }
    adapter.disconnect(&id, tx).await?;
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: ws.id,
        })
        .await?;

    let SimulatorResult::Started(io) = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(SimulatorKind::SocketIo),
        })
        .await?
    else {
        return Err("Missing Socket.IO service".into());
    };
    let mut adapter = SocketIoAdapter::default();
    let id = SessionId::new("feedback-socketio")?;
    let (tx, mut rx) = mpsc::channel(128);
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::SocketIo(SocketIoConnectionConfig {
                security: Default::default(),
                url: format!("http://{}", io.bound_address),
                path: "/socket.io".into(),
                auth: None,
                headers: Vec::new(),
            }),
            tx.clone(),
        )
        .await?;
    connected(&mut rx).await?;
    adapter
        .execute(
            &id,
            ProtocolOperation::SocketIoEmit {
                event: "echo".into(),
                payload: serde_json::json!({"plain":true}),
            },
            tx.clone(),
        )
        .await?;
    loop {
        match next(&mut rx).await? {
            ProtocolEvent::OperationCompleted { description, .. } => {
                assert!(description.contains("acknowledgement not requested"));
                break;
            }
            ProtocolEvent::OperationQueued { .. } => {
                return Err("Transport completion mislabeled queued".into())
            }
            ProtocolEvent::Error { message, .. } => return Err(message.into()),
            _ => {}
        }
    }
    adapter
        .execute(
            &id,
            ProtocolOperation::SocketIoEmitWithAck {
                event: "message-with-ack".into(),
                payload: serde_json::json!({"ack":true}),
                timeout_ms: 2000,
            },
            tx.clone(),
        )
        .await?;
    let mut ack_seen = false;
    loop {
        match next(&mut rx).await? {
            ProtocolEvent::SocketIoMessageReceived { destination, .. }
                if destination.ends_with("(ack)") =>
            {
                ack_seen = true
            }
            ProtocolEvent::OperationCompleted { description, .. } => {
                assert!(ack_seen && description.contains("acknowledged"));
                break;
            }
            ProtocolEvent::OperationQueued { .. } => {
                return Err("Peer confirmation mislabeled queued".into())
            }
            ProtocolEvent::Error { message, .. } => return Err(message.into()),
            _ => {}
        }
    }
    let error = adapter
        .execute(
            &id,
            ProtocolOperation::SocketIoEmitWithAck {
                event: "unhandled".into(),
                payload: serde_json::json!(null),
                timeout_ms: 100,
            },
            tx.clone(),
        )
        .await
        .unwrap_err();
    assert!(error.user_message().contains("delivery is unknown"));
    adapter.disconnect(&id, tx).await?;
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: io.id,
        })
        .await?;
    println!("PASS: WebSocket transport/echo distinction; Socket.IO no-ack/ack/unknown timeout; explicit cleanup, no replay");
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}
