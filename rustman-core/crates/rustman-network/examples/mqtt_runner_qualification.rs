//! Real headless Runner plus bounded loopback peers using the upstream MQTT codec.
use rumqttc::mqttbytes::v4::{
    ConnAck, ConnectReturnCode, Packet, PubAck, Publish, SubAck, SubscribeReasonCode,
};
use rustman_application::domain::request::{
    MqttDefinition, MqttMessageInput, MqttQos, PayloadEncoding, ProtocolDefinition,
    RequestDefinition, SecretInput,
};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use serde_json::{json, Value};
use std::{
    error::Error, num::NonZeroUsize, path::PathBuf, process::Stdio, sync::Arc, time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Notify,
    time::timeout,
};
use tokio_util::task::AbortOnDropHandle;
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

struct Harness {
    directory: PathBuf,
    cli: PathBuf,
    storage: PathBuf,
}
impl Harness {
    async fn run(
        &self,
        name: &str,
        bundle: &Value,
        inputs: Option<Value>,
        interrupt: Option<Arc<Notify>>,
    ) -> Result<(i32, Option<Value>)> {
        let input = self.directory.join(format!("{name}.json"));
        let report = self.directory.join(format!("{name}-report.json"));
        let junit = self.directory.join(format!("{name}-report.xml"));
        tokio::fs::write(&input, serde_json::to_vec_pretty(bundle)?).await?;
        let mut command = tokio::process::Command::new(&self.cli);
        command
            .arg("--storage-worker")
            .arg(&self.storage)
            .arg("run-bundle")
            .arg("--input")
            .arg(&input)
            .arg("--report")
            .arg(&report)
            .arg("--junit")
            .arg(&junit)
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if inputs.is_some() {
            command.arg("--inputs-stdin").stdin(Stdio::piped());
        }
        let mut child = command.spawn()?;
        if let Some(inputs) = inputs {
            let mut stdin = child.stdin.take().ok_or("Missing input pipe")?;
            stdin.write_all(&serde_json::to_vec(&inputs)?).await?;
            stdin.shutdown().await?;
        }
        let pid = child.id().ok_or("Missing child PID")?;
        let signal = interrupt.map(|notify| {
            AbortOnDropHandle::new(tokio::spawn(async move {
                timeout(Duration::from_secs(12), notify.notified()).await?;
                let status = tokio::process::Command::new("kill")
                    .args(["-INT", &pid.to_string()])
                    .status()
                    .await?;
                assert!(status.success());
                Ok::<_, Box<dyn Error + Send + Sync>>(())
            }))
        });
        let output = timeout(Duration::from_secs(25), child.wait_with_output()).await??;
        if let Some(signal) = signal {
            signal.await??;
        }
        tokio::fs::write(
            self.directory.join(format!("{name}-stdout.log")),
            &output.stdout,
        )
        .await?;
        tokio::fs::write(
            self.directory.join(format!("{name}-stderr.log")),
            &output.stderr,
        )
        .await?;
        let document = if report.is_file() {
            Some(serde_json::from_slice(&tokio::fs::read(&report).await?)?)
        } else {
            None
        };
        if document.is_some() {
            assert!(junit.is_file());
            for bytes in [
                &output.stdout,
                &tokio::fs::read(&report).await?,
                &tokio::fs::read(&junit).await?,
            ] {
                let text = String::from_utf8_lossy(bytes);
                assert!(!text.contains("private-payload") && !text.contains("private-password"));
            }
        }
        Ok((output.status.code().unwrap_or(-1), document))
    }
}
fn input(url: &str, qos: MqttQos) -> MqttDefinition {
    MqttDefinition {
        url: url.into(),
        client_id: "interactive-do-not-reuse".into(),
        publish_encoding: PayloadEncoding::Hex,
        publish: MqttMessageInput {
            topic: "runner/qualification".into(),
            message: "00ff4142430a".into(),
            qos,
            retain: false,
        },
        ..Default::default()
    }
}
fn bundle(input: MqttDefinition, rule: &str, millis: u64) -> Value {
    let definition = RequestDefinition::new("MQTT scenario", ProtocolDefinition::Mqtt(input));
    json!({"format":"rustman-workflow","version":2,"data":{
        "format":"rustman-collections","version":1,"credentials_included":false,
        "collections":[{"id":0,"parent":null,"name":"MQTT Runner qualification"}],
        "requests":[{"collection":0,"definition":definition}],"environments":[]},
        "profiles":[{"name":"MQTT smoke","collection":0,"requests":[0],"environment":null,
        "options":{"iterations":1,"delay_ms":0,"timeout_ms":millis,"stop_on_failure":true},
        "rules":[{"request":0,"rules":{"assertions":[{"kind":rule}],"extractors":[]}}],"fixtures":[]}]})
}
fn check(result: (i32, Option<Value>), code: i32, status: &str) -> Value {
    assert_eq!(result.0, code);
    let report = result.1.expect("Expected report");
    assert_eq!(report["report"]["results"][0]["protocol"], "Mqtt");
    assert_eq!(report["report"]["results"][0]["status"], status, "{report}");
    report
}

#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(150), qualify()).await?
}
async fn qualify() -> Result<()> {
    let target = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").ok_or("Source paths.sh")?);
    let root = PathBuf::from(std::env::var_os("RUSTMAN_ACCEPTANCE_ROOT").ok_or("Source paths.sh")?);
    let directory = root
        .join("mqtt-runner")
        .join(rustman_protocol_api::ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&directory).await?;
    let harness = Harness {
        directory,
        cli: target.join("debug/rustman-runner"),
        storage: target.join("debug/rustman-storaged"),
    };
    assert!(harness.cli.is_file() && harness.storage.is_file());
    let manager = SimulatorManager::with_worker_executable(
        NonZeroUsize::new(1).unwrap(),
        target.join("debug/rustman-sim"),
    );
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(SimulatorKind::Mqtt),
        })
        .await?
    else {
        return Err("No broker".into());
    };
    let result = broker_cases(&harness, &instance.endpoints[0].uri).await;
    manager.execute(SimulatorCommand::Shutdown).await?;
    drop(TcpListener::bind(instance.bound_address).await?);
    result?;
    for mode in [
        "reject",
        "wrong-ack",
        "unmatched",
        "retained-only",
        "ack-timeout",
        "deadline",
        "cancel",
        "close",
        "events",
        "bytes",
    ] {
        fault_case(&harness, mode).await?;
    }
    for mode in [
        "invalid-topic",
        "invalid-payload",
        "missing-variable",
        "last-will",
        "tls-unavailable",
        "excluded-credential",
        "wrong-rule",
    ] {
        no_connect_case(&harness, mode).await?;
    }
    println!(
        "PASS: MQTT Runner qualification; artifacts {}",
        harness.directory.display()
    );
    Ok(())
}
async fn broker_cases(h: &Harness, url: &str) -> Result<()> {
    for (n, qos) in MqttQos::ALL.into_iter().enumerate() {
        for rule in ["mqtt_publish", "mqtt_round_trip"] {
            let report = check(
                h.run(
                    &format!("{rule}-qos-{n}"),
                    &bundle(input(url, qos), rule, 6000),
                    None,
                    None,
                )
                .await?,
                0,
                "Passed",
            );
            let detail = report["report"]["results"][0]["detail"].as_str().unwrap();
            assert!(if rule == "mqtt_round_trip" {
                detail.contains("non-retained")
            } else if n == 0 {
                detail.contains("no broker")
            } else {
                detail.contains("subscriber delivery not verified")
            });
        }
    }
    let mut mqtt = input(url, MqttQos::AtLeastOnce);
    mqtt.publish_encoding = PayloadEncoding::Json;
    mqtt.publish.topic = "runner/{{scope}}".into();
    mqtt.publish.message = r#"{"marker":"{{marker}}","ok":true}"#.into();
    let mut data = bundle(mqtt, "mqtt_round_trip", 6000);
    data["profiles"][0]["rules"][0]["rules"]["assertions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"equals","pointer":"/ok","value":true}));
    let report = check(h.run("dataset", &data, Some(json!({"dataset":[
        {"variables":[{"name":"scope","value":"one"},{"name":"marker","value":"private-payload-one"}]},
        {"variables":[{"name":"scope","value":"two"},{"name":"marker","value":"private-payload-two"}]}]})), None).await?, 0, "Passed");
    let rows = report["report"]["results"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .all(|r| r["status"] == "Passed" && r["passed_tests"] == 2));
    let mut mqtt = input(url, MqttQos::AtLeastOnce);
    mqtt.publish.message.clear();
    mqtt.publish.retain = true;
    check(
        h.run(
            "empty-retain",
            &bundle(mqtt, "mqtt_round_trip", 6000),
            None,
            None,
        )
        .await?,
        0,
        "Passed",
    );
    println!("PASS: real CLI QoS 0/1/2 publish and exact binary match, empty Retain, JSON datasets and safe JSON/JUnit reports");
    Ok(())
}

// Fault peers use unmodified rumqttc framing, not an alternative product broker.
async fn read_packet(socket: &mut TcpStream) -> Result<Packet> {
    let mut buffer = Default::default();
    loop {
        match Packet::read(&mut buffer, 1024 * 1024) {
            Ok(packet) => return Ok(packet),
            Err(rumqttc::mqttbytes::Error::InsufficientBytes(_)) => {}
            Err(e) => return Err(e.into()),
        }
        buffer.extend_from_slice(&[timeout(Duration::from_secs(16), socket.read_u8()).await??]);
    }
}
async fn write_packet(socket: &mut TcpStream, packet: Packet) -> Result<()> {
    let mut buffer = Default::default();
    packet.write(&mut buffer, 1024 * 1024)?;
    socket.write_all(&buffer).await?;
    Ok(())
}
async fn fault_case(h: &Harness, mode: &'static str) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let notify = Arc::new(Notify::new());
    let stop = notify.clone();
    let peer = AbortOnDropHandle::new(tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await?;
        let Packet::Connect(connect) = read_packet(&mut socket).await? else {
            return Err("No CONNECT".into());
        };
        assert!(
            connect.clean_session
                && connect.client_id != "interactive-do-not-reuse"
                && connect.client_id.len() == 23
        );
        assert!(connect.last_will.is_none());
        write_packet(
            &mut socket,
            Packet::ConnAck(ConnAck::new(ConnectReturnCode::Success, false)),
        )
        .await?;
        let Packet::Subscribe(sub) = read_packet(&mut socket).await? else {
            return Err("No SUBSCRIBE".into());
        };
        if mode == "wrong-ack" {
            write_packet(
                &mut socket,
                Packet::SubAck(SubAck::new(
                    sub.pkid + 1,
                    vec![SubscribeReasonCode::Success(rumqttc::QoS::AtLeastOnce)],
                )),
            )
            .await?;
            assert!(
                timeout(Duration::from_millis(150), socket.read_u8())
                    .await
                    .is_err(),
                "Published before matching SUBACK"
            );
        }
        write_packet(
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
            let Packet::Publish(publish) = read_packet(&mut socket).await? else {
                return Err("No PUBLISH".into());
            };
            if mode == "cancel" {
                stop.notify_one();
            }
            if mode == "close" {
                drop(socket);
                assert!(
                    timeout(Duration::from_millis(1400), listener.accept())
                        .await
                        .is_err(),
                    "Unexpected reconnect after peer close"
                );
                return Ok(());
            }
            if !matches!(mode, "ack-timeout" | "deadline" | "cancel") {
                write_packet(&mut socket, Packet::PubAck(PubAck::new(publish.pkid))).await?;
                if mode == "unmatched" {
                    write_packet(
                        &mut socket,
                        Packet::Publish(Publish::new(
                            "other/topic",
                            rumqttc::QoS::AtMostOnce,
                            publish.payload.clone(),
                        )),
                    )
                    .await?;
                    write_packet(
                        &mut socket,
                        Packet::Publish(Publish::new(
                            &publish.topic,
                            rumqttc::QoS::AtMostOnce,
                            b"wrong".to_vec(),
                        )),
                    )
                    .await?;
                }
                if matches!(mode, "events" | "bytes") {
                    for _ in 0..300 {
                        let bytes = if mode == "bytes" {
                            vec![1; 8192]
                        } else {
                            vec![1]
                        };
                        if write_packet(
                            &mut socket,
                            Packet::Publish(Publish::new("noise", rumqttc::QoS::AtMostOnce, bytes)),
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                    }
                } else {
                    let mut message = Publish::new(
                        &publish.topic,
                        rumqttc::QoS::AtMostOnce,
                        publish.payload.clone(),
                    );
                    message.retain = mode == "retained-only";
                    write_packet(&mut socket, Packet::Publish(message)).await?;
                }
            }
        }
        // Only DISCONNECT/EOF is allowed now: no retries or second publish.
        match read_packet(&mut socket).await {
            Ok(Packet::Disconnect) => {}
            Err(e)
                if e.downcast_ref::<std::io::Error>().is_some_and(|e| {
                    matches!(
                        e.kind(),
                        std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
                    )
                }) =>
            {
                // The step has closed its transport.
            }
            other => {
                return Err(format!("Unexpected packet after terminal outcome: {other:?}").into())
            }
        }
        assert!(
            timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_err(),
            "Unexpected reconnect"
        );
        Ok::<_, Box<dyn Error + Send + Sync>>(())
    }));
    let millis = if mode == "ack-timeout" {
        15000
    } else if matches!(mode, "deadline" | "retained-only") {
        1500
    } else {
        6000
    };
    let mut data = bundle(
        input(&format!("mqtt://{addr}"), MqttQos::AtLeastOnce),
        "mqtt_round_trip",
        millis,
    );
    if mode == "cancel" {
        data["profiles"][0]["options"]["iterations"] = json!(3);
    }
    let result = h
        .run(mode, &data, None, (mode == "cancel").then_some(notify))
        .await?;
    let (code, status) = match mode {
        "wrong-ack" | "unmatched" => (0, "Passed"),
        "ack-timeout" | "deadline" | "retained-only" => (1, "TimedOut"),
        "cancel" => (3, "Canceled"),
        _ => (1, "Failed"),
    };
    let report = check(result, code, status);
    if mode == "cancel" {
        let rows = report["report"]["results"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows[1..].iter().all(|r| r["status"] == "Skipped"));
    }
    if matches!(mode, "events" | "bytes") {
        assert!(report["report"]["results"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("budget"));
    }
    timeout(Duration::from_secs(5), peer).await???;
    println!("PASS: real CLI {mode}, explicit outcome, no replay/reconnect and peer cleanup");
    Ok(())
}
async fn no_connect_case(h: &Harness, mode: &str) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let mut mqtt = input(
        &format!("mqtt://{}", listener.local_addr()?),
        MqttQos::AtLeastOnce,
    );
    match mode {
        "invalid-topic" => mqtt.publish.topic = "bad/#".into(),
        "invalid-payload" => mqtt.publish.message = "not-hex".into(),
        "missing-variable" => mqtt.publish.topic = "{{missing}}".into(),
        "last-will" => mqtt.last_will.topic = "will".into(),
        "tls-unavailable" => {
            mqtt.tls_profile = Some(rustman_application::domain::tls::TlsProfileRef::Unavailable)
        }
        "excluded-credential" => {
            mqtt.username = "private-user".into();
            mqtt.password = SecretInput::Known("private-password".into());
        }
        _ => {}
    }
    let mut data = bundle(mqtt, "mqtt_publish", 1500);
    if mode == "wrong-rule" {
        data["profiles"][0]["rules"][0]["rules"]["assertions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"exists","pointer":"/ok"}));
    }
    let result = h.run(mode, &data, None, None).await?;
    if matches!(mode, "invalid-topic" | "invalid-payload") {
        check(result, 1, "Failed");
    } else {
        assert_eq!(result.0, 2);
        assert!(result.1.is_none());
    }
    assert!(timeout(Duration::from_millis(150), listener.accept())
        .await
        .is_err());
    println!("PASS: {mode} rejected without connecting");
    Ok(())
}
