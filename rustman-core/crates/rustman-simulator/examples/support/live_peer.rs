//! Shared real adapter peers for finite manual-service acceptance examples.
use rustman_network::{SocketIoAdapter, SseAdapter, WebSocketAdapter};
use rustman_protocol_api::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::time::Duration;
use tokio::sync::mpsc;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub struct Peer {
    adapter: Box<dyn ProtocolAdapter>,
    id: SessionId,
    tx: mpsc::Sender<ProtocolEvent>,
    rx: mpsc::Receiver<ProtocolEvent>,
}
impl Peer {
    pub async fn connect(
        kind: SimulatorKind,
        address: std::net::SocketAddr,
        name: &str,
    ) -> Result<Self> {
        let (mut adapter, config): (Box<dyn ProtocolAdapter>, _) = match kind {
            SimulatorKind::WebSocket => (
                Box::new(WebSocketAdapter::default()),
                ProtocolConfig::WebSocket(WebSocketConnectionConfig {
                    url: format!("ws://{address}/ws/live"),
                    headers: vec![],
                    subprotocols: vec![],
                    timeout_ms: 2000,
                    accept_invalid_certificates: false,
                    accept_invalid_hostnames: false,
                    max_message_bytes: 65536,
                    security: Default::default(),
                }),
            ),
            SimulatorKind::Sse => (
                Box::new(SseAdapter::default()),
                ProtocolConfig::Sse(SseConnectionConfig {
                    url: format!("http://{address}/sse/live"),
                    event_type: "manual".into(),
                    headers: vec![],
                    security: Default::default(),
                }),
            ),
            SimulatorKind::SocketIo => (
                Box::new(SocketIoAdapter::default()),
                ProtocolConfig::SocketIo(SocketIoConnectionConfig {
                    url: format!("http://{address}/rustman"),
                    path: "/socket.io".into(),
                    auth: None,
                    headers: vec![],
                    security: Default::default(),
                }),
            ),
            _ => unreachable!(),
        };
        let (tx, rx) = mpsc::channel(128);
        let id = SessionId::new(name)?;
        adapter.connect(id.clone(), config, tx.clone()).await?;
        let mut peer = Self {
            adapter,
            id,
            tx,
            rx,
        };
        loop {
            match peer.next().await? {
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                } => break,
                ProtocolEvent::Error { message, .. } => return Err(message.into()),
                _ => {}
            }
        }
        Ok(peer)
    }
    async fn next(&mut self) -> Result<ProtocolEvent> {
        tokio::time::timeout(Duration::from_secs(8), self.rx.recv())
            .await?
            .ok_or_else(|| "Missing peer event".into())
    }
    pub async fn expect(&mut self, marker: &str) -> Result<()> {
        loop {
            match self.next().await? {
                ProtocolEvent::MessageReceived { payload, .. } => {
                    assert_eq!(payload, marker.as_bytes());
                    return Ok(());
                }
                ProtocolEvent::SocketIoMessageReceived {
                    destination,
                    original_json,
                    ..
                } => {
                    assert_eq!(destination, "manual");
                    let data: serde_json::Value = serde_json::from_slice(&original_json)?;
                    assert!(
                        data == serde_json::json!({"marker":marker})
                            || data == serde_json::json!(["manual",{"marker":marker}])
                    );
                    return Ok(());
                }
                ProtocolEvent::Error { message, .. } => return Err(message.into()),
                _ => {}
            }
        }
    }
    pub async fn close(&mut self) -> Result<()> {
        self.adapter.disconnect(&self.id, self.tx.clone()).await?;
        self.adapter.shutdown(self.tx.clone()).await?;
        Ok(())
    }
}
pub fn event(kind: SimulatorKind, marker: &str) -> LiveServiceEvent {
    match kind {
        SimulatorKind::WebSocket => LiveServiceEvent::WebSocket {
            payload: WebSocketServicePayload::Text {
                content: marker.into(),
            },
        },
        SimulatorKind::Sse => LiveServiceEvent::Sse {
            message: marker.into(),
            event: "manual".into(),
            id: "once".into(),
        },
        SimulatorKind::SocketIo => LiveServiceEvent::SocketIo {
            message: serde_json::json!({"marker":marker}).to_string(),
            event: "manual".into(),
            attachments: vec![],
        },
        _ => unreachable!(),
    }
}
pub async fn inventory(
    manager: &SimulatorManager,
    id: &SimulatorId,
    count: usize,
) -> Result<Vec<String>> {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let SimulatorResult::LivePeers(snapshot) = manager
                .execute(SimulatorCommand::ListLivePeers {
                    simulator_id: id.clone(),
                })
                .await?
            else {
                return Err("Missing peer inventory".into());
            };
            assert_eq!(&snapshot.simulator_id, id);
            assert!(snapshot.peer_ids.len() <= 128);
            if snapshot.total == count {
                return Ok(snapshot.peer_ids);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?
}
