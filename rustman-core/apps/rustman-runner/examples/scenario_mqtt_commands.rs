//! Finite command/reply qualification with real storage and unmodified MQTT codecs.
#[path="support/portable_example.rs"]
mod portable_example;
use rumqttc::mqttbytes::v4::{
    ConnAck, ConnectReturnCode, Packet, PubAck, Publish, SubAck, SubscribeReasonCode,
};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{
            MqttDefinition, MqttMessageInput, MqttQos, ProtocolDefinition, RequestDefinition,
        },
        runner_rules::{Assertion, StepRules},
        scenario::{MqttReply, ScenarioProfile, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(80), qualify()).await?
}
async fn qualify() -> Result<()> {
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?);
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-mqtt-commands")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &target.join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let result = exercise(&owner, &root).await;
    owner.close().await;
    result?;
    println!("PASS: correlated MQTT replies, acknowledged readiness, repeated-step isolation, retained/stale filtering, failure, deadline and Stop; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    let services = rustman_runner_host::local_fixtures();
    for mode in [
        "broker",
        "pass",
        "failed-check",
        "retained-only",
        "wrong-correlation",
        "cancel",
        "reject",
        "invalid-command",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        if mode == "broker" {
            let profile=rustman_simulator_api::SimulatorProfile::loopback(rustman_simulator_api::SimulatorKind::Mqtt);
            tokio::fs::create_dir_all(root.join("examples")).await?;
            tokio::fs::write(root.join("examples/mqtt-broker.service.json"),serde_json::to_string_pretty(&profile)?).await?;
        }
        let instance = if mode == "broker" {
            Some(
                services
                    .start(rustman_simulator_api::SimulatorProfile::loopback(
                        rustman_simulator_api::SimulatorKind::Mqtt,
                    ))
                    .await?,
            )
        } else {
            None
        };
        let address = instance
            .as_ref()
            .map(|s| s.bound_address)
            .unwrap_or(listener.local_addr()?);
        let ready = Arc::new(Notify::new());
        let signal = ready.clone();
        let count = if matches!(mode, "pass" | "broker") {
            4
        } else {
            1
        };
        let device_ready = Arc::new(Notify::new());
        let ready_sender = device_ready.clone();
        let peer = AbortOnDropHandle::new(tokio::spawn(async move {
            if mode == "broker" {
                return device(address, count, ready_sender).await;
            }
            if mode == "invalid-command" {
                assert!(
                    tokio::time::timeout(Duration::from_millis(500), listener.accept())
                        .await
                        .is_err(),
                    "Invalid command opened a socket"
                );
                return Ok(Vec::new());
            }
            let mut ids = Vec::new();
            for _ in 0..count {
                let (mut socket, _) = listener.accept().await?;
                let Packet::Connect(connect) = read(&mut socket).await? else {
                    return Err("Expected CONNECT".into());
                };
                assert!(connect.clean_session && connect.last_will.is_none());
                write(
                    &mut socket,
                    Packet::ConnAck(ConnAck::new(ConnectReturnCode::Success, false)),
                )
                .await?;
                let Packet::Subscribe(sub) = read(&mut socket).await? else {
                    return Err("Expected SUBSCRIBE before command".into());
                };
                assert_eq!(sub.filters.len(), 1);
                let topic = sub.filters[0].path.clone();
                assert_eq!(topic, "device/replies");
                assert!(
                    tokio::time::timeout(Duration::from_millis(40), socket.read_u8())
                        .await
                        .is_err(),
                    "Command published before SUBACK"
                );
                write(
                    &mut socket,
                    Packet::SubAck(SubAck::new(
                        sub.pkid,
                        vec![if mode == "reject" {
                            SubscribeReasonCode::Failure
                        } else {
                            SubscribeReasonCode::Success(rumqttc::QoS::AtLeastOnce)
                        }],
                    )),
                )
                .await?;
                if mode != "reject" {
                    let Packet::Publish(command) = read(&mut socket).await? else {
                        return Err("Expected command".into());
                    };
                    assert_eq!(command.topic, "device/commands");
                    assert!(!command.retain);
                    let json: serde_json::Value = serde_json::from_slice(&command.payload)?;
                    let id = json["correlation_id"]
                        .as_str()
                        .ok_or("No command correlation")?
                        .to_string();
                    ids.push(id.clone());
                    write(&mut socket, Packet::PubAck(PubAck::new(command.pkid))).await?;
                    // None of these can satisfy the business result.
                    send_reply(&mut socket, &topic, "previous-execution", false, true).await?;
                    send_reply(&mut socket, "unrelated/reply", &id, false, true).await?;
                    send_reply(&mut socket, &topic, &id, true, true).await?;
                    if matches!(mode, "pass" | "failed-check") {
                        send_reply(
                            &mut socket,
                            &topic,
                            &id,
                            false,
                            matches!(mode, "pass" | "broker"),
                        )
                        .await?;
                    }
                    signal.notify_one();
                }
                match read(&mut socket).await {
                    Ok(Packet::Disconnect) => {}
                    Err(error)
                        if error.downcast_ref::<std::io::Error>().is_some_and(|e| {
                            matches!(
                                e.kind(),
                                std::io::ErrorKind::UnexpectedEof
                                    | std::io::ErrorKind::ConnectionReset
                            )
                        }) => {}
                    other => {
                        return Err(
                            format!("Expected acknowledged socket close, got {other:?}").into()
                        )
                    }
                }
            }
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(ids)
        }));
        if mode == "broker" { device_ready.notified().await; }
        let mut workspace =
            DesktopWorkspace::create(Arc::new(owner.clone()), format!("MQTT {mode}")).await?;
        let collection = workspace
            .create_collection(None, "Device commands".into())
            .await?
            .value
            .id;
        let request = workspace
            .create_definition(RequestDefinition::new(
                "Device command",
                ProtocolDefinition::Mqtt(MqttDefinition {
                    url: format!("mqtt://{address}"),
                    publish: MqttMessageInput {
                        topic: "device/commands".into(),
                        message: if mode == "invalid-command" {
                            "{\"correlation_id\":\"stale\"}".into()
                        } else {
                            "{\"correlation_id\":\"{{STEP_CORRELATION_ID}}\",\"command\":\"read\"}"
                                .into()
                        },
                        qos: MqttQos::AtLeastOnce,
                        retain: false,
                    },
                    ..Default::default()
                }),
            ))
            .await?;
        workspace.save_request(request, Some(collection)).await?;
        let mut profile = ScenarioProfile {
            version: 1,
            id: RunProfileId::new(),
            name: format!("Command {mode}"),
            collection,
            environment: None,
            options: RunOptions {
                iterations: if matches!(mode, "pass" | "broker") {
                    2
                } else {
                    1
                },
                timeout_ms: 1000,
                ..Default::default()
            },
            steps: vec![ScenarioStep {
                id: StepId::new(),
                name: "Await business reply".into(),
                source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(request),
                action: StepAction::MqttCommand(MqttReply {
                    topic: "device/replies".into(),
                    command_pointer: "/correlation_id".into(),
                    reply_pointer: "/correlation_id".into(),
                }),
                bindings: vec![],
                rules: StepRules {
                    assertions: vec![Assertion::Equals {
                        pointer: "/ok".into(),
                        value: true.into(),
                    }],
                    extractors: vec![],
                },
            }],
        };
        if matches!(mode, "pass" | "broker") {
            let mut duplicate = profile.steps[0].clone();
            duplicate.id = StepId::new();
            profile.steps.push(duplicate);
        }
        let (mut captured, runtime_inputs) = if matches!(mode, "broker" | "failed-check") {
            portable_example::capture(owner, &workspace, profile, root, &format!("mqtt-command-reply-{mode}")).await?
        } else { (workspace.capture_scenario(profile, None).await?, Default::default()) };
        let prep = rustman_application::preparation::PreparationOptions::default();
        captured
            .plan_mut()
            .bind_inputs(runtime_inputs, &prep.authentication, false)?;
        let executor = rustman_runner_host::executor(
            rustman_runner_host::grpc_service(),
            Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
            prep,
        );
        let token = CancellationToken::new();
        let cancel = token.clone();
        let canceler = AbortOnDropHandle::new(tokio::spawn(async move {
            if mode == "cancel" {
                ready.notified().await;
                cancel.cancel();
            }
        }));
        let id = ExecutionId::new();
        let (progress, _) = tokio::sync::watch::channel(RunProgress {
            id,
            total: captured.total(),
            completed: 0,
            active: None,
        });
        let report = captured.run(id, 1, &executor, token, progress).await;
        canceler.await?;
        let ids = peer.await??;
        if matches!(mode, "pass" | "broker") {
            assert_eq!(report.report.status, RunStatus::Completed);
            assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 4);
        } else {
            assert_eq!(
                report.report.results[0].status,
                match mode {
                    "cancel" => StepStatus::Canceled,
                    "retained-only" | "wrong-correlation" => StepStatus::TimedOut,
                    _ => StepStatus::Failed,
                }
            );
        }
        if mode == "failed-check" {
            assert_eq!(report.report.results[0].failed_tests, 1);
        }
        let text = report.export()?;
        assert!(ids.iter().all(|id| !text.contains(id)));
        tokio::fs::write(root.join(format!("{mode}.json")), text).await?;
        if let Some(instance) = instance {
            services.stop(instance.id).await?;
            drop(TcpListener::bind(address).await?);
        }
    }
    services.shutdown().await?;
    Ok(())
}
async fn device(
    address: std::net::SocketAddr,
    count: usize,
    ready: Arc<Notify>,
) -> Result<Vec<String>> {
    let mut options = rumqttc::MqttOptions::new(
        "qualification-device",
        address.ip().to_string(),
        address.port(),
    );
    options.set_clean_session(true);
    let (client, mut events) = rumqttc::AsyncClient::new(options, 16);
    client
        .subscribe("device/commands", rumqttc::QoS::AtLeastOnce)
        .await?;
    let mut ids = Vec::new();
    let mut acknowledged = 0;
    loop {
        match events.poll().await? {
            rumqttc::Event::Incoming(rumqttc::Packet::SubAck(_)) => ready.notify_one(),
            rumqttc::Event::Incoming(rumqttc::Packet::Publish(command)) => {
                let value: serde_json::Value = serde_json::from_slice(&command.payload)?;
                let id = value["correlation_id"]
                    .as_str()
                    .ok_or("Missing correlation")?
                    .to_string();
                client
                    .publish(
                        "device/replies",
                        rumqttc::QoS::AtLeastOnce,
                        false,
                        serde_json::to_vec(&serde_json::json!({"correlation_id":id,"ok":true}))?,
                    )
                    .await?;
                ids.push(id);
            }
            rumqttc::Event::Incoming(rumqttc::Packet::PubAck(_)) => {
                acknowledged += 1;
                if acknowledged == count {
                    return Ok(ids);
                }
            }
            _ => {}
        }
    }
}
async fn send_reply(
    socket: &mut TcpStream,
    topic: &str,
    id: &str,
    retained: bool,
    ok: bool,
) -> Result<()> {
    let mut publish = Publish::new(
        topic,
        rumqttc::QoS::AtMostOnce,
        serde_json::to_vec(&serde_json::json!({"correlation_id":id,"ok":ok}))?,
    );
    publish.retain = retained;
    write(socket, Packet::Publish(publish)).await
}
async fn read(socket: &mut TcpStream) -> Result<Packet> {
    let mut buffer = Default::default();
    loop {
        match Packet::read(&mut buffer, 1024 * 1024) {
            Ok(packet) => return Ok(packet),
            Err(rumqttc::mqttbytes::Error::InsufficientBytes(_)) => {}
            Err(e) => return Err(e.into()),
        }
        buffer.extend_from_slice(&[
            tokio::time::timeout(Duration::from_secs(8), socket.read_u8()).await??,
        ]);
    }
}
async fn write(socket: &mut TcpStream, packet: Packet) -> Result<()> {
    let mut buffer = Default::default();
    packet.write(&mut buffer, 1024 * 1024)?;
    socket.write_all(&buffer).await?;
    Ok(())
}
