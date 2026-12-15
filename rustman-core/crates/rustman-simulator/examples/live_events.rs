//! Real adapter/server acceptance. No external peer qualification.
use rustman_network::{SocketIoAdapter, SseAdapter, WebSocketAdapter};
use rustman_protocol_api::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::time::Duration;
use tokio::sync::mpsc;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

async fn next(rx: &mut mpsc::Receiver<ProtocolEvent>) -> Result<ProtocolEvent> {
    tokio::time::timeout(Duration::from_secs(8), rx.recv())
        .await?
        .ok_or_else(|| "Missing client event".into())
}
async fn qualify(kind: SimulatorKind) -> Result<()> {
    let manager = SimulatorManager::default();
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(kind),
        })
        .await?
    else {
        panic!("missing service")
    };
    let address = instance.bound_address;
    let SimulatorResult::RuntimeSnapshot(initial) = manager
        .execute(SimulatorCommand::RuntimeSnapshot {
            simulator_id: instance.id.clone(),
        })
        .await?
    else {
        panic!("missing runtime snapshot")
    };
    assert_eq!(initial.configured_bind.port(), 0);
    assert_eq!(initial.listening, address);
    assert_eq!(initial.listener_task_finished, Some(false));
    assert_eq!(initial.manual_receivers, Some(0));
    assert_eq!(initial.resets, 0);

    let message = if kind == SimulatorKind::SocketIo {
            r#"{"value":42}"#
        } else {
            "exact payload\nsecond line"
        }
        .to_string();
    let event = match kind {
        SimulatorKind::WebSocket => LiveServiceEvent::WebSocket {
            payload: WebSocketServicePayload::Text { content: message.clone() },
        },
        SimulatorKind::Sse => LiveServiceEvent::Sse { message: message.clone(), event: "manual".into(), id: "explicit-id".into() },
        SimulatorKind::SocketIo => LiveServiceEvent::SocketIo { message: message.clone(), event: "manual".into(), attachments: vec![] },
        _ => unreachable!(),
    };
    let send = || SimulatorCommand::SendLiveEvent {
        simulator_id: instance.id.clone(),
        event: event.clone(),
    };
    assert!(
        manager.execute(send()).await.is_err(),
        "no-peer send must not retain a message"
    );
    let mut bad = event.clone();
    match &mut bad {
        LiveServiceEvent::WebSocket { payload: WebSocketServicePayload::Text { content } } => *content = "x".repeat(16 * 1024 + 1),
        LiveServiceEvent::Sse { message, .. } | LiveServiceEvent::SocketIo { message, .. } => *message = "x".repeat(16 * 1024 + 1),
        _ => unreachable!(),
    }
    assert!(
        manager
            .execute(SimulatorCommand::SendLiveEvent {
                simulator_id: instance.id.clone(),
                event: bad
            })
            .await
            .is_err()
    );
    let (mut adapter, config): (Box<dyn ProtocolAdapter>, _) = match kind {
        SimulatorKind::WebSocket => (
            Box::new(WebSocketAdapter::default()),
            ProtocolConfig::WebSocket(WebSocketConnectionConfig {
                url: format!("ws://{address}/ws/live"),
                headers: Vec::new(),
                subprotocols: Vec::new(),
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
                headers: Vec::new(),
                security: Default::default(),
            }),
        ),
        SimulatorKind::SocketIo => (
            Box::new(SocketIoAdapter::default()),
            ProtocolConfig::SocketIo(SocketIoConnectionConfig {
                url: format!("http://{address}/rustman"),
                path: "/socket.io".into(),
                auth: None,
                headers: Vec::new(),
                security: Default::default(),
            }),
        ),
        _ => unreachable!(),
    };
    let (tx, mut rx) = mpsc::channel(128);
    let id = SessionId::new("manual-service-acceptance")?;
    adapter.connect(id.clone(), config, tx.clone()).await?;
    loop {
        match next(&mut rx).await? {
            ProtocolEvent::ConnectionStateChanged {
                state: ConnectionState::Connected,
                ..
            } => break,
            ProtocolEvent::Error { message, .. } => return Err(message.into()),
            _ => {}
        }
    }
    assert_eq!(
        manager.execute(send()).await?,
        SimulatorResult::LiveEventQueued { receivers: 1 }
    );
    loop {
        match next(&mut rx).await? {
            ProtocolEvent::MessageReceived { payload, .. } => {
                assert_eq!(payload, message.as_bytes());
                break;
            }
            ProtocolEvent::SocketIoMessageReceived {
                original_json,
                destination,
                attachments,
                ..
            } => {
                assert_eq!(destination, "manual");
                assert!(attachments.is_empty());
                let value: serde_json::Value = serde_json::from_slice(&original_json)?;
                assert!(
                    value == serde_json::json!({"value":42})
                        || value == serde_json::json!(["manual", {"value":42}])
                );
                break;
            }
            ProtocolEvent::Error { message, .. } => return Err(message.into()),
            _ => {}
        }
    }

    if kind == SimulatorKind::WebSocket {
        for bytes in [vec![0, 255, 128, 10], Vec::new()] {
            let event = LiveServiceEvent::WebSocket {
                payload: WebSocketServicePayload::Binary { bytes: bytes.clone() },
            };
            assert_eq!(manager.execute(SimulatorCommand::SendLiveEvent {
                simulator_id: instance.id.clone(), event,
            }).await?, SimulatorResult::LiveEventQueued { receivers: 1 });
            loop {
                match next(&mut rx).await? {
                    ProtocolEvent::MessageReceived { payload, .. } => { assert_eq!(payload, bytes); break; }
                    ProtocolEvent::Error { message, .. } => return Err(message.into()),
                    _ => {},
                }
            }
        }
    }
    if kind == SimulatorKind::SocketIo {
        for expected in [vec![vec![0, 255, 128, 10]], vec![vec![0, 255], vec![], vec![65, 10]]] {
            let event = LiveServiceEvent::SocketIo { message: r#"{"manual":true}"#.into(),
                event: "manual".into(), attachments: expected.clone() };
            let serialized = serde_json::to_vec(&event)?;
            assert_eq!(serde_json::from_slice::<LiveServiceEvent>(&serialized)?, event);
            assert_eq!(manager.execute(SimulatorCommand::SendLiveEvent {
                simulator_id: instance.id.clone(), event,
            }).await?, SimulatorResult::LiveEventQueued { receivers: 1 });
            loop {
                match next(&mut rx).await? {
                    ProtocolEvent::SocketIoMessageReceived { destination, attachments, original_json, .. } => {
                        assert_eq!(destination, "manual");
                        assert_eq!(attachments, expected);
                        assert!(String::from_utf8(original_json)?.contains("manual"));
                        break;
                    }
                    ProtocolEvent::Error { message, .. } => return Err(message.into()),
                    _ => {},
                }
            }
        }
        for invalid in [
            LiveServiceEvent::SocketIo { message: "{".into(), event: "manual".into(), attachments: vec![] },
            LiveServiceEvent::SocketIo { message: "{}".into(), event: "disconnect".into(), attachments: vec![] },
            LiveServiceEvent::SocketIo { message: "{}".into(), event: "manual".into(), attachments: vec![vec![]; 9] },
            LiveServiceEvent::SocketIo { message: "{}".into(), event: "manual".into(), attachments: vec![vec![0; 256 * 1024 + 1]] },
        ] {
            assert!(manager.execute(SimulatorCommand::SendLiveEvent {
                simulator_id: instance.id.clone(), event: invalid,
            }).await.is_err());
        }
        assert!(tokio::time::timeout(Duration::from_millis(150), rx.recv()).await.is_err(),
            "Rejected events must not arrive at the client");
    }

    let SimulatorResult::RuntimeSnapshot(observed) = manager
        .execute(SimulatorCommand::RuntimeSnapshot {
            simulator_id: instance.id.clone(),
        })
        .await?
    else {
        panic!("missing runtime snapshot")
    };
    assert_eq!(observed.manual_receivers, Some(1));
    assert!(observed.system_observations > initial.system_observations);
    assert!(!observed.runtime_reset_supported);
    assert!(manager
        .execute(SimulatorCommand::Reset {
            simulator_id: instance.id.clone(),
        })
        .await.is_err());
    let SimulatorResult::RuntimeSnapshot(reset) = manager
        .execute(SimulatorCommand::RuntimeSnapshot {
            simulator_id: instance.id.clone(),
        })
        .await?
    else {
        panic!("missing reset snapshot")
    };
    assert_eq!(reset.resets, 0);
    assert!(reset.inbound_observations >= observed.inbound_observations);
    assert!(reset.outbound_observations >= observed.outbound_observations);
    assert_eq!(reset.manual_receivers, Some(1));
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id.clone(),
        })
        .await?;
    assert!(
        manager.execute(send()).await.is_err(),
        "retired instance must reject events"
    );
    assert!(
        manager
            .execute(SimulatorCommand::RuntimeSnapshot {
                simulator_id: instance.id.clone()
            })
            .await
            .is_err()
    );
    adapter.disconnect(&id, tx).await?;
    let rebound = tokio::net::TcpListener::bind(address).await?;
    drop(rebound);
    let SimulatorResult::Started(restarted) = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(kind),
        })
        .await?
    else {
        panic!("missing restart")
    };
    assert_ne!(instance.id, restarted.id);
    assert!(manager.execute(send()).await.is_err());
    manager.execute(SimulatorCommand::Shutdown).await?;
    println!(
        "PASS {kind:?}: no peers, bounded validation, exact event, Stop/drain, stale ID, restart isolation and truthful runtime/reset snapshots"
    );
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), async {
        for kind in [
            SimulatorKind::WebSocket,
            SimulatorKind::Sse,
            SimulatorKind::SocketIo,
        ] {
            qualify(kind).await?;
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    })
    .await??;
    Ok(())
}
