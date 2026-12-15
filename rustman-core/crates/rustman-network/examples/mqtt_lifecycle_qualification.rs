//! Bounded internal loopback and fault qualification; not device certification.
use rumqttc::mqttbytes::v4::{ConnAck, ConnectReturnCode, Packet, SubAck, SubscribeReasonCode};
use rustman_network::MqttAdapter;
use rustman_protocol_api::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{error::Error, num::NonZeroUsize, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::timeout,
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const WAIT: Duration = Duration::from_secs(5);

struct Client {
    adapter: MqttAdapter,
    id: SessionId,
    tx: mpsc::Sender<ProtocolEvent>,
    rx: mpsc::Receiver<ProtocolEvent>,
    messages: std::collections::VecDeque<ProtocolEvent>,
}
impl Client {
    async fn connect(url: &str, name: &str, will: Option<MqttLastWillConfig>) -> Result<Self> {
        let (tx, rx) = mpsc::channel(128);
        let mut client = Self {
            adapter: MqttAdapter::default(),
            id: SessionId::new(name)?,
            tx,
            rx,
            messages: Default::default(),
        };
        client
            .adapter
            .connect(
                client.id.clone(),
                ProtocolConfig::Mqtt(MqttConnectionConfig {
                    tls: None,
                    url: url.into(),
                    client_id: name.into(),
                    username: String::new(),
                    password: String::new(),
                    keep_alive_secs: 30,
                    clean_session: true,
                    last_will: will,
                }),
                client.tx.clone(),
            )
            .await?;
        client
            .next(|e| {
                matches!(
                    e,
                    ProtocolEvent::ConnectionStateChanged {
                        state: ConnectionState::Connected,
                        ..
                    }
                )
            })
            .await?;
        Ok(client)
    }
    async fn next(&mut self, predicate: impl Fn(&ProtocolEvent) -> bool) -> Result<ProtocolEvent> {
        if let Some(index) = self.messages.iter().position(&predicate) {
            return Ok(self.messages.remove(index).unwrap());
        }
        timeout(WAIT, async {
            while let Some(event) = self.rx.recv().await {
                if predicate(&event) {
                    return Ok(event);
                }
                if matches!(event, ProtocolEvent::MqttMessageReceived { .. }) {
                    self.messages.push_back(event);
                }
            }
            Err("Event source closed".into())
        })
        .await?
    }
    async fn execute(&mut self, operation: ProtocolOperation) -> Result<MqttConfirmation> {
        let (expected_action, expected_topic) = match &operation {
            ProtocolOperation::MqttPublish { topic, .. } => (MqttAction::Publish, topic.clone()),
            ProtocolOperation::MqttSubscribe { topic, .. } => {
                (MqttAction::Subscribe, topic.clone())
            }
            ProtocolOperation::MqttUnsubscribe { topic } => {
                (MqttAction::Unsubscribe, topic.clone())
            }
            _ => unreachable!(),
        };
        timeout(
            Duration::from_secs(12),
            self.adapter.execute(&self.id, operation, self.tx.clone()),
        )
        .await??;
        let event = self.next(|e| matches!(e, ProtocolEvent::MqttConfirmed { action, topic, .. } if *action == expected_action && topic == &expected_topic)).await?;
        let ProtocolEvent::MqttConfirmed { confirmation, .. } = event else {
            unreachable!()
        };
        Ok(confirmation)
    }
    async fn subscribe(&mut self, topic: &str) -> Result<()> {
        assert!(matches!(
            self.execute(ProtocolOperation::MqttSubscribe {
                topic: topic.into(),
                qos: MqttQos::AtLeastOnce
            })
            .await?,
            MqttConfirmation::Acknowledged {
                granted_qos: Some(MqttQos::AtLeastOnce)
            }
        ));
        Ok(())
    }
    async fn publish(
        &mut self,
        topic: &str,
        payload: &[u8],
        retain: bool,
        qos: MqttQos,
    ) -> Result<()> {
        let result = self
            .execute(ProtocolOperation::MqttPublish {
                topic: topic.into(),
                payload: payload.to_vec(),
                retain,
                qos,
            })
            .await?;
        assert_eq!(
            result,
            if qos == MqttQos::AtMostOnce {
                MqttConfirmation::Transmitted
            } else {
                MqttConfirmation::Acknowledged { granted_qos: None }
            }
        );
        Ok(())
    }
    async fn message(&mut self, topic: &str, expected: &[u8]) -> Result<MqttMessageMetadata> {
        let event = self.next(|e| matches!(e, ProtocolEvent::MqttMessageReceived { topic: t, payload, .. } if t == topic && payload == expected)).await?;
        let ProtocolEvent::MqttMessageReceived { metadata, .. } = event else {
            unreachable!()
        };
        Ok(metadata)
    }
    async fn no_message(&mut self) -> Result<()> {
        assert!(
            self.messages.is_empty(),
            "Unexpected message buffered before observation window"
        );
        assert!(
            timeout(Duration::from_millis(500), async {
                while let Some(event) = self.rx.recv().await {
                    if matches!(event, ProtocolEvent::MqttMessageReceived { .. }) {
                        return;
                    }
                }
            })
            .await
            .is_err(),
            "Unexpected message during observation window"
        );
        Ok(())
    }
    async fn disconnect(&mut self) -> Result<()> {
        self.adapter.disconnect(&self.id, self.tx.clone()).await?;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    rustman_network::install_tls_provider();
    timeout(Duration::from_secs(80), qualify()).await?
}

async fn qualify() -> Result<()> {
    let worker = std::env::var_os("RUSTMAN_SIM_EXE")
        .ok_or("Set RUSTMAN_SIM_EXE to the shared dev helper")?;
    let manager = SimulatorManager::with_worker_executable(NonZeroUsize::new(1).unwrap(), worker);
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(SimulatorKind::Mqtt),
        })
        .await?
    else {
        return Err("Broker did not start".into());
    };
    let url = instance.endpoints[0].uri.clone();
    let result = broker_workflows(&url).await;
    manager.execute(SimulatorCommand::Shutdown).await?;
    let listener = TcpListener::bind(instance.bound_address).await?;
    drop(listener);
    result?;
    println!("PASS: supervised broker shutdown releases listener");
    for fault in [
        Fault::WrongAck,
        Fault::Reject,
        Fault::Timeout,
        Fault::Cancel,
        Fault::RuntimeTimeout,
        Fault::RuntimeCancel,
    ] {
        fault_workflow(fault).await?;
    }
    Ok(())
}

async fn broker_workflows(url: &str) -> Result<()> {
    let mut observer = Client::connect(url, "lifecycle-observer", None).await?;
    observer.subscribe("lifecycle/+").await?;
    let mut publisher = Client::connect(url, "lifecycle-publisher", None).await?;
    for qos in [
        MqttQos::AtMostOnce,
        MqttQos::AtLeastOnce,
        MqttQos::ExactlyOnce,
    ] {
        publisher
            .publish("lifecycle/bytes", &[0, 255, 65, 10], false, qos)
            .await?;
        let metadata = observer
            .message("lifecycle/bytes", &[0, 255, 65, 10])
            .await?;
        assert!(!metadata.retain && !metadata.dup);
        if qos == MqttQos::AtMostOnce && metadata.qos != MqttQos::AtMostOnce {
            println!(
                "UNSUPPORTED: rumqttd forwards QoS 0 publication at {:?} to QoS 1 subscription; not a delivery-QoS conformance fixture",
                metadata.qos
            );
        }
    }
    println!("PASS: QoS 0 transmitted, QoS 1/2 broker confirmed; wildcard exact binary bytes");

    publisher
        .publish("retained/value", b"remembered", true, MqttQos::AtLeastOnce)
        .await?;
    // Use a separate stream for confirmation so retained delivery is not consumed
    // while seeking SUBACK in the subscription helper.
    observer
        .adapter
        .execute(
            &observer.id,
            ProtocolOperation::MqttSubscribe {
                topic: "retained/#".into(),
                qos: MqttQos::AtLeastOnce,
            },
            observer.tx.clone(),
        )
        .await?;
    assert!(
        observer
            .message("retained/value", b"remembered")
            .await?
            .retain
    );
    publisher
        .publish("retained/value", b"", true, MqttQos::AtLeastOnce)
        .await?;
    observer.message("retained/value", b"").await?;
    let mut late = Client::connect(url, "lifecycle-late", None).await?;
    late.subscribe("retained/#").await?;
    late.no_message().await?;
    late.disconnect().await?;
    println!("PASS: retained delivery and zero-byte retained deletion");

    observer
        .execute(ProtocolOperation::MqttUnsubscribe {
            topic: "lifecycle/+".into(),
        })
        .await?;
    publisher
        .publish(
            "lifecycle/bytes",
            b"not-subscribed",
            false,
            MqttQos::AtLeastOnce,
        )
        .await?;
    observer.no_message().await?;
    println!("PASS: UNSUBACK and no later matching delivery in bounded window");

    observer.subscribe("will/#").await?;
    let will = || {
        Some(MqttLastWillConfig {
            topic: "will/state".into(),
            payload: b"offline".to_vec(),
            qos: MqttQos::AtLeastOnce,
            retain: false,
        })
    };
    let mut graceful = Client::connect(url, "lifecycle-graceful", will()).await?;
    graceful.disconnect().await?;
    observer.no_message().await?;
    let abrupt = Client::connect(url, "lifecycle-abrupt", will()).await?;
    drop(abrupt);
    observer.message("will/state", b"offline").await?;
    println!("PASS: graceful disconnect suppresses will; dropped transport emits will");
    publisher.disconnect().await?;
    observer.disconnect().await?;
    Ok(())
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    WrongAck,
    Reject,
    Timeout,
    Cancel,
    RuntimeTimeout,
    RuntimeCancel,
}

// Fault peer uses the unchanged upstream packet codec, not a product broker stack.
async fn read_packet(stream: &mut TcpStream) -> Result<Packet> {
    let mut buffer = Default::default();
    loop {
        match Packet::read(&mut buffer, 64 * 1024) {
            Ok(packet) => return Ok(packet),
            Err(rumqttc::mqttbytes::Error::InsufficientBytes(_)) => {}
            Err(error) => return Err(error.into()),
        }
        // Single-byte reads retain framing without losing a following packet.
        let byte = timeout(Duration::from_secs(15), stream.read_u8()).await??;
        buffer.extend_from_slice(&[byte]);
    }
}
async fn write_packet(stream: &mut TcpStream, packet: Packet) -> Result<()> {
    let mut buffer = Default::default();
    packet.write(&mut buffer, 64 * 1024)?;
    stream.write_all(&buffer).await?;
    Ok(())
}

async fn fault_workflow(fault: Fault) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let peer = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await?;
        assert!(matches!(
            read_packet(&mut socket).await?,
            Packet::Connect(_)
        ));
        write_packet(
            &mut socket,
            Packet::ConnAck(ConnAck::new(ConnectReturnCode::Success, false)),
        )
        .await?;
        match fault {
            Fault::WrongAck | Fault::Reject => {
                let Packet::Subscribe(sub) = read_packet(&mut socket).await? else {
                    return Err("Expected SUBSCRIBE".into());
                };
                if matches!(fault, Fault::WrongAck) {
                    write_packet(
                        &mut socket,
                        Packet::SubAck(SubAck::new(
                            sub.pkid + 1,
                            vec![SubscribeReasonCode::Success(rumqttc::QoS::ExactlyOnce)],
                        )),
                    )
                    .await?;
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                let code = if matches!(fault, Fault::Reject) {
                    SubscribeReasonCode::Failure
                } else {
                    SubscribeReasonCode::Success(rumqttc::QoS::AtMostOnce)
                };
                write_packet(
                    &mut socket,
                    Packet::SubAck(SubAck::new(sub.pkid, vec![code])),
                )
                .await?;
                assert!(matches!(
                    read_packet(&mut socket).await?,
                    Packet::Disconnect
                ));
            }
            Fault::Timeout | Fault::Cancel | Fault::RuntimeTimeout | Fault::RuntimeCancel => {
                assert!(matches!(
                    read_packet(&mut socket).await?,
                    Packet::Publish(_)
                ));
                let mut byte = [0];
                assert_eq!(
                    timeout(Duration::from_secs(12), socket.read(&mut byte)).await??,
                    0,
                    "Uncertain publish must close transport without replay"
                );
            }
        }
        Ok::<_, Box<dyn Error + Send + Sync>>(())
    }));
    if matches!(fault, Fault::RuntimeTimeout | Fault::RuntimeCancel) {
        qualify_runtime_fault(&format!("mqtt://{address}"), fault).await?;
        timeout(Duration::from_secs(15), peer).await???;
        println!("PASS: application/runtime {fault:?}, explicit terminal outcome and cleanup");
        return Ok(());
    }
    let mut client = Client::connect(&format!("mqtt://{address}"), "fault-client", None).await?;
    match fault {
        Fault::WrongAck | Fault::Reject => {
            let result = client
                .adapter
                .execute(
                    &client.id,
                    ProtocolOperation::MqttSubscribe {
                        topic: "fault/topic".into(),
                        qos: MqttQos::AtLeastOnce,
                    },
                    client.tx.clone(),
                )
                .await;
            let event = client
                .next(|e| matches!(e, ProtocolEvent::MqttConfirmed { .. }))
                .await?;
            let ProtocolEvent::MqttConfirmed { confirmation, .. } = event else {
                unreachable!()
            };
            assert_eq!(
                confirmation,
                if matches!(fault, Fault::Reject) {
                    MqttConfirmation::Rejected
                } else {
                    MqttConfirmation::Acknowledged {
                        granted_qos: Some(MqttQos::AtMostOnce),
                    }
                }
            );
            assert_eq!(result.is_err(), matches!(fault, Fault::Reject));
            client.disconnect().await?;
        }
        Fault::Timeout | Fault::Cancel => {
            let operation = ProtocolOperation::MqttPublish {
                topic: "fault/topic".into(),
                payload: b"once".to_vec(),
                qos: MqttQos::AtLeastOnce,
                retain: false,
            };
            let result = timeout(
                if matches!(fault, Fault::Cancel) {
                    Duration::from_millis(250)
                } else {
                    Duration::from_secs(12)
                },
                client
                    .adapter
                    .execute(&client.id, operation, client.tx.clone()),
            )
            .await;
            if matches!(fault, Fault::Cancel) {
                assert!(result.is_err());
            } else {
                assert!(result?.is_err());
                let event = client
                    .next(|e| matches!(e, ProtocolEvent::MqttConfirmed { .. }))
                    .await?;
                assert!(matches!(
                    event,
                    ProtocolEvent::MqttConfirmed {
                        confirmation: MqttConfirmation::TimedOut,
                        ..
                    }
                ));
            }
            client
                .next(|e| {
                    matches!(
                        e,
                        ProtocolEvent::ConnectionStateChanged {
                            state: ConnectionState::Disconnected,
                            ..
                        }
                    )
                })
                .await?;
        }
        Fault::RuntimeTimeout | Fault::RuntimeCancel => unreachable!(),
    }
    timeout(Duration::from_secs(15), peer).await???;
    println!("PASS: fault {fault:?}, correlated outcome and bounded transport cleanup");
    Ok(())
}

async fn qualify_runtime_fault(url: &str, fault: Fault) -> Result<()> {
    use rustman_application::sessions::network_sessions;
    use rustman_protocol_runtime::{AdapterRegistration, spawn_protocol_runtime};
    let (runtime, events) = spawn_protocol_runtime(vec![AdapterRegistration::of::<MqttAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, events);
    let id = SessionId::new("runtime-fault")?;
    sessions.send(ProtocolCommand::Connect {
        session_id: id.clone(),
        config: ProtocolConfig::Mqtt(MqttConnectionConfig {
            tls: None,
            url: url.into(),
            client_id: "runtime-fault".into(),
            username: String::new(),
            password: String::new(),
            keep_alive_secs: 30,
            clean_session: true,
            last_will: None,
        }),
    })?;
    timeout(WAIT, async {
        loop {
            if matches!(
                events.recv().await,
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
    let execution_id = ExecutionId::new();
    sessions.send(ProtocolCommand::Execute {
        session_id: id,
        execution_id,
        operation: ProtocolOperation::MqttPublish {
            topic: "fault/topic".into(),
            payload: b"once".to_vec(),
            qos: MqttQos::AtLeastOnce,
            retain: false,
        },
    })?;
    if matches!(fault, Fault::RuntimeCancel) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        sessions.cancel_current_execution(&SessionId::new("runtime-fault")?)?;
    }
    let mut outcome = None;
    let mut timed_out = false;
    timeout(Duration::from_secs(14), async {
        while let Some(event) = events.recv().await {
            match event {
                ProtocolEvent::ExecutionEvent {
                    execution_id: actual,
                    event,
                } if actual == execution_id => {
                    timed_out |= matches!(
                        *event,
                        ProtocolEvent::MqttConfirmed {
                            confirmation: MqttConfirmation::TimedOut,
                            ..
                        }
                    );
                }
                ProtocolEvent::ExecutionFinished {
                    execution_id: actual,
                    outcome: result,
                    ..
                } if actual == execution_id => {
                    outcome = Some(result);
                }
                ProtocolEvent::Error { message, .. } => {
                    timed_out |= message.contains("confirmation timed out");
                }
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Disconnected,
                    ..
                } => break,
                _ => {}
            }
        }
    })
    .await?;
    if matches!(fault, Fault::RuntimeTimeout) {
        assert!(
            timed_out,
            "Timeout detail must reach the application before terminal disconnect"
        );
    }
    assert!(
        matches!(
            outcome,
            Some(ExecutionOutcome::Failed(_) | ExecutionOutcome::Canceled)
        ),
        "No successful completion after uncertainty: {outcome:?}"
    );
    sessions.shutdown().await?;
    Ok(())
}
