//! Bounded real-client/broker workflow; not external-broker qualification.
use anyhow::{Context, Result, ensure};
use rustman_application::{
    mqtt::topics::ObservedTopics,
    protocol::*,
    simulator::{SimulatorKind, SimulatorProfile},
};
use rustman_infrastructure::simulator::assemble_local_simulators;
use rustman_network::MqttAdapter;
use std::{num::NonZeroUsize, path::PathBuf, time::Duration};
use tokio::sync::mpsc;

async fn message(
    rx: &mut mpsc::Receiver<ProtocolEvent>,
) -> Result<(String, Vec<u8>, MqttMessageMetadata)> {
    loop {
        match rx.recv().await.context("MQTT event source ended")? {
            ProtocolEvent::MqttMessageReceived {
                topic,
                payload,
                metadata,
                ..
            } => return Ok((topic, payload, metadata)),
            ProtocolEvent::Error { message, .. } => anyhow::bail!(message),
            _ => {}
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("mqtt-topics-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let (services, _events) = assemble_local_simulators(NonZeroUsize::new(1).unwrap());
    let server = services
        .start(SimulatorProfile::loopback(SimulatorKind::Mqtt))
        .await?;
    let id = SessionId::new("mqtt-topics")?;
    let (tx, mut rx) = mpsc::channel(64);
    let mut adapter = MqttAdapter::without_reconnect();
    let result = async {
        adapter
            .connect(
                id.clone(),
                ProtocolConfig::Mqtt(MqttConnectionConfig {
                    url: server
                        .endpoints
                        .first()
                        .context("broker endpoint")?
                        .uri
                        .clone(),
                    client_id: "rustman-topics-fixture".into(),
                    username: String::new(),
                    password: String::new(),
                    clean_session: true,
                    keep_alive_secs: 30,
                    last_will: None,
                    tls: None,
                }),
                tx.clone(),
            )
            .await?;
        loop {
            if matches!(
                rx.recv().await.context("connect event")?,
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                }
            ) {
                break;
            }
        }
        let topic = "rustman/observed/fixture".to_owned();
        adapter
            .execute(
                &id,
                ProtocolOperation::MqttSubscribe {
                    topic: topic.clone(),
                    qos: MqttQos::AtMostOnce,
                },
                tx.clone(),
            )
            .await?;
        let mut topics = ObservedTopics::default();
        for payload in [vec![0, 255, 128], vec![]] {
            adapter
                .execute(
                    &id,
                    ProtocolOperation::MqttPublish {
                        topic: topic.clone(),
                        payload: payload.clone(),
                        qos: MqttQos::AtMostOnce,
                        retain: true,
                    },
                    tx.clone(),
                )
                .await?;
            let (received_topic, received, metadata) =
                tokio::time::timeout(Duration::from_secs(3), message(&mut rx)).await??;
            ensure!(
                received == payload && received_topic == topic,
                "binary and zero-length delivery"
            );
            topics.observe(&received_topic, received.len(), metadata, "fixture".into());
        }
        ensure!(
            topics.rows().len() == 1
                && topics.rows()[0].messages == 2
                && topics.rows()[0].last_payload_bytes == 0
        );
        adapter
            .execute(
                &id,
                ProtocolOperation::MqttUnsubscribe {
                    topic: topic.clone(),
                },
                tx.clone(),
            )
            .await?;
        adapter
            .execute(
                &id,
                ProtocolOperation::MqttSubscribe {
                    topic,
                    qos: MqttQos::AtMostOnce,
                },
                tx.clone(),
            )
            .await?;
        ensure!(
            tokio::time::timeout(Duration::from_millis(750), message(&mut rx))
                .await
                .is_err(),
            "no retained replay observed after deletion"
        );
        let metadata = MqttMessageMetadata {
            qos: MqttQos::AtMostOnce,
            retain: false,
            dup: false,
        };
        for index in 0..300 {
            topics.observe(&format!("topic/{index}"), index, metadata, "fixture".into());
        }
        ensure!(
            topics.rows().len() == 256 && topics.omitted == 45,
            "bounded distinct-topic inventory"
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let client_stop = adapter.shutdown(tx).await;
    let service_stop = services.stop(server.id).await;
    services.shutdown().await?;
    result?;
    client_stop?;
    service_stop?;
    std::fs::write(root.join("receipt.json"), b"{\"result\":\"passed\",\"binary_and_zero_byte_qos0\":true,\"no_retained_replay_observed_ms\":750,\"observed_topic_limit\":256,\"scope\":\"internal rumqttd loopback only; QoS forwarding conformance remains unsupported\"}")?;
    println!("MQTT topics passed: {}", root.display());
    Ok(())
}
