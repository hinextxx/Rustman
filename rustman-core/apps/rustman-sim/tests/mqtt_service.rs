use std::num::NonZeroUsize;
use std::time::Duration;

use rustman_application::sessions::{NetworkSessionEvents, network_sessions};
use rustman_network::MqttAdapter;
use rustman_protocol_api::{
    ConnectionState, ExecutionId, MqttConnectionConfig, MqttQos, ProtocolCommand, ProtocolConfig,
    ProtocolEvent, ProtocolKind, ProtocolOperation, SessionId,
};
use rustman_protocol_runtime::{AdapterRegistration, spawn_protocol_runtime};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::{
    SimulatorCommand, SimulatorControlPort, SimulatorKind, SimulatorProfile, SimulatorResult,
};

#[tokio::test]
async fn application_mqtt_session_round_trips_through_supervised_broker() {
    let manager = SimulatorManager::with_worker_executable(
        NonZeroUsize::new(1).unwrap(),
        env!("CARGO_BIN_EXE_rustman-sim"),
    );
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Mqtt);
    profile.config =
        rustman_simulator_api::SimulatorConfig::Mqtt(rustman_simulator_api::MqttServerConfig {
            max_connections: 8,
            max_payload_bytes: 4096,
            max_inflight: 4,
            ..Default::default()
        });
    let result = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .expect("start MQTT broker");
    let SimulatorResult::Started(instance) = result else {
        panic!("unexpected start result");
    };
    let endpoint = instance
        .endpoints
        .iter()
        .find(|endpoint| endpoint.name == "MQTT broker")
        .expect("MQTT endpoint")
        .uri
        .clone();

    let (runtime, events) = spawn_protocol_runtime(vec![AdapterRegistration::of::<MqttAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, events);
    let session_id = SessionId::new("mqtt-simulator").unwrap();
    for cycle in 0..2 {
        let expected = format!("hello from Rustman {cycle}").into_bytes();
        sessions
            .send(ProtocolCommand::Connect {
                session_id: session_id.clone(),
                config: ProtocolConfig::Mqtt(MqttConnectionConfig {
                    tls: None,
                    url: endpoint.clone(),
                    client_id: "rustman-simulator-client".into(),
                    username: String::new(),
                    password: String::new(),
                    keep_alive_secs: 5,
                    clean_session: true,
                    last_will: None,
                }),
            })
            .expect("queue MQTT connection");
        matching(&mut events, |event| {
            matches!(
                event,
                ProtocolEvent::ConnectionStateChanged {
                    kind: ProtocolKind::Mqtt,
                    state: ConnectionState::Connected,
                    ..
                }
            )
        })
        .await;

        sessions
            .send(ProtocolCommand::Execute {
                session_id: session_id.clone(),
                execution_id: ExecutionId::new(),
                operation: ProtocolOperation::MqttSubscribe {
                    topic: "rustman/simulator/#".into(),
                    qos: MqttQos::AtLeastOnce,
                },
            })
            .expect("queue MQTT subscription");
        matching(&mut events, |event| {
            matches!(event, ProtocolEvent::ExecutionFinished { .. })
        })
        .await;
        sessions
            .send(ProtocolCommand::Execute {
                session_id: session_id.clone(),
                execution_id: ExecutionId::new(),
                operation: ProtocolOperation::MqttPublish {
                    topic: "rustman/simulator/echo".into(),
                    payload: expected.clone(),
                    qos: MqttQos::AtLeastOnce,
                    retain: false,
                },
            })
            .expect("queue MQTT publish");
        let message = matching(&mut events, |event| {
            matches!(
                event,
                ProtocolEvent::MqttMessageReceived {
                    topic: destination,
                    payload,
                    ..
                } if destination == "rustman/simulator/echo" && payload == &expected
            )
        })
        .await;
        assert!(matches!(message, ProtocolEvent::MqttMessageReceived { .. }));

        sessions
            .send(ProtocolCommand::Disconnect {
                session_id: session_id.clone(),
            })
            .expect("queue MQTT disconnect");
        matching(&mut events, |event| {
            matches!(
                event,
                ProtocolEvent::ConnectionStateChanged {
                    session_id: event_session_id,
                    state: ConnectionState::Disconnected,
                    ..
                } if event_session_id == &session_id
            )
        })
        .await;
    }
    let address = instance.bound_address;
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        })
        .await
        .expect("stop MQTT broker");
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .expect("stopped MQTT broker releases its listener");
    drop(listener);
}

async fn matching(
    receiver: &mut NetworkSessionEvents,
    predicate: impl Fn(&ProtocolEvent) -> bool,
) -> ProtocolEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = receiver.recv().await {
            let event = event.into_payload();
            if predicate(&event) {
                return event;
            }
            if let ProtocolEvent::Error { message, .. } = event {
                panic!("unexpected protocol error: {message}");
            }
        }
        panic!("protocol event stream ended");
    })
    .await
    .expect("operation timed out")
}
