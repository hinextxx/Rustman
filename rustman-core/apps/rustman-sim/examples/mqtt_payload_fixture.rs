//! Explicit loopback-only publisher for native binary-inspection acceptance.
use rustman_application::sessions::network_sessions;
use rustman_network::{MqttAdapter, SocketIoAdapter};
use rustman_protocol_api::{
    ConnectionState, ExecutionId, MqttConnectionConfig, MqttQos, ProtocolCommand, ProtocolConfig,
    ProtocolEvent, ProtocolOperation, SessionId, SocketIoConnectionConfig,
};
use rustman_protocol_runtime::{AdapterRegistration, spawn_protocol_runtime};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::{
    SimulatorCommand, SimulatorControlPort, SimulatorKind, SimulatorProfile, SimulatorResult,
};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let argument = std::env::args().nth(1).ok_or(
        "Pass the isolated broker port, or --self-check and the current rustman-sim worker path",
    )?;
    if argument == "--self-check" {
        let worker = std::env::args()
            .nth(2)
            .ok_or("Pass the shared default-dev rustman-sim worker path")?;
        let manager = SimulatorManager::with_worker_executable(
            std::num::NonZeroUsize::new(1).unwrap(),
            worker,
        );
        for kind in [SimulatorKind::Mqtt, SimulatorKind::SocketIo] {
            let SimulatorResult::Started(instance) = manager
                .execute(SimulatorCommand::Start {
                    profile: SimulatorProfile::loopback(kind),
                })
                .await?
            else {
                return Err("Service did not start".into());
            };
            let result = if kind == SimulatorKind::Mqtt {
                mqtt_roundtrip(instance.bound_address.port()).await
            } else {
                socketio_roundtrip(instance.bound_address.port()).await
            };
            manager
                .execute(SimulatorCommand::Stop {
                    simulator_id: instance.id,
                })
                .await?;
            let listener = tokio::net::TcpListener::bind(instance.bound_address).await?;
            drop(listener);
            result?;
        }
        return Ok(());
    }
    mqtt_roundtrip(argument.parse::<u16>()?).await
}

async fn mqtt_roundtrip(port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let (runtime, events) = spawn_protocol_runtime(vec![AdapterRegistration::of::<MqttAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, events);
    let id = SessionId::new("native-payload-fixture")?;
    sessions.send(ProtocolCommand::Connect {
        session_id: id.clone(),
        config: ProtocolConfig::Mqtt(MqttConnectionConfig {
            tls: None,
            url: format!("mqtt://127.0.0.1:{port}"),
            client_id: "rustman-native-payload-fixture".into(),
            username: String::new(),
            password: String::new(),
            keep_alive_secs: 5,
            clean_session: true,
            last_will: None,
        }),
    })?;
    let result = tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(event) = events.recv().await {
            if matches!(
                event.into_payload(),
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                }
            ) {
                break;
            }
        }
        let topic = "native/regression".to_string();
        for operation in [
            ProtocolOperation::MqttSubscribe {
                topic: topic.clone(),
                qos: MqttQos::AtLeastOnce,
            },
            ProtocolOperation::MqttPublish {
                topic,
                payload: vec![0, 255, 65, 66, 67, 10],
                qos: MqttQos::AtLeastOnce,
                retain: false,
            },
        ] {
            sessions.send(ProtocolCommand::Execute {
                execution_id: ExecutionId::new(),
                session_id: id.clone(),
                operation,
            })?;
        }
        while let Some(event) = events.recv().await {
            if let ProtocolEvent::MessageReceived { payload, .. } = event.into_payload() {
                if payload == [0, 255, 65, 66, 67, 10] {
                    return Ok::<_, Box<dyn std::error::Error>>(());
                }
            }
        }
        Err("Fixture event channel closed before loopback reception".into())
    })
    .await;
    sessions.send(ProtocolCommand::Disconnect { session_id: id })?;
    result??;
    println!("Published and received 00 ff 41 42 43 0a on native/regression");
    Ok(())
}

async fn socketio_roundtrip(port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let (runtime, events) =
        spawn_protocol_runtime(vec![AdapterRegistration::of::<SocketIoAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, events);
    let id = SessionId::new("native-socketio-payload-fixture")?;
    sessions.send(ProtocolCommand::Connect {
        session_id: id.clone(),
        config: ProtocolConfig::SocketIo(SocketIoConnectionConfig {
            url: format!("http://127.0.0.1:{port}"),
            path: "/socket.io".into(),
            auth: None,
            headers: vec![],
            security: Default::default(),
        }),
    })?;
    let result = tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(event) = events.recv().await {
            if matches!(
                event.into_payload(),
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                }
            ) {
                break;
            }
        }
        sessions.send(ProtocolCommand::Execute {
            session_id: id.clone(),
            execution_id: ExecutionId::new(),
            operation: ProtocolOperation::SocketIoEmit {
                event: "echo.binary".into(),
                payload: serde_json::json!([0, 255, 65, 66, 67, 10]),
            },
        })?;
        while let Some(event) = events.recv().await {
            if let ProtocolEvent::SocketIoMessageReceived {
                destination,
                original_json,
                attachments,
                ..
            } = event.into_payload()
            {
                if destination == "echo.binary" {
                    let envelope: serde_json::Value = serde_json::from_slice(&original_json)?;
                    if envelope[0] != "echo.binary" || attachments != [vec![0, 255, 65, 66, 67, 10]]
                    {
                        return Err(
                            "Socket.IO envelope or binary bytes differ from the authored payload"
                                .into(),
                        );
                    }
                    return Ok::<_, Box<dyn std::error::Error>>(());
                }
            }
        }
        Err("Socket.IO fixture closed before binary reception".into())
    })
    .await;
    sessions.send(ProtocolCommand::Disconnect { session_id: id })?;
    result??;
    println!("Received Socket.IO JSON envelope and exact attachment 00 ff 41 42 43 0a");
    Ok(())
}
