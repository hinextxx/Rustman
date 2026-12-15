use std::{num::NonZeroUsize, path::PathBuf, time::Duration};

use rustman_network::{MqttAdapter, SocketIoAdapter};
use rustman_protocol_api::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use tokio::sync::mpsc;

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/rustman-network/tests/fixtures/tls")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn server_tls() -> HttpServerTlsFiles {
    HttpServerTlsFiles {
        certificate_file: fixture("server.pem"),
        private_key_file: fixture("server-key.pem"),
        client_ca_file: Some(fixture("ca.pem")),
    }
}

fn material(origin: &str) -> TlsClientConfig {
    TlsClientConfig {
        origin: origin.into(),
        ca_pem: Some(std::fs::read(fixture("ca.pem")).unwrap()),
        client_certificate_pem: Some(std::fs::read(fixture("client.pem")).unwrap()),
        client_key_pem: Some(std::fs::read(fixture("client-key.pem")).unwrap().into()),
    }
}

async fn next(
    rx: &mut mpsc::Receiver<ProtocolEvent>,
    predicate: impl Fn(&ProtocolEvent) -> bool,
) -> ProtocolEvent {
    tokio::time::timeout(Duration::from_secs(8), async {
        while let Some(event) = rx.recv().await {
            if predicate(&event) {
                return event;
            }
            if let ProtocolEvent::Error { message, .. } = event {
                panic!("Unexpected error: {message}");
            }
        }
        panic!("Event stream ended");
    })
    .await
    .expect("Protocol event timed out")
}

fn connected(event: &ProtocolEvent) -> bool {
    matches!(
        event,
        ProtocolEvent::ConnectionStateChanged {
            state: ConnectionState::Connected,
            ..
        }
    )
}

async fn rejection(rx: &mut mpsc::Receiver<ProtocolEvent>) {
    let event = next(rx, |event| matches!(event, ProtocolEvent::Error { .. })).await;
    let ProtocolEvent::Error {
        message,
        will_retry,
        ..
    } = event
    else {
        unreachable!()
    };
    assert!(
        !will_retry,
        "Terminal failure must not reconnect: {message}"
    );
    for secret in ["test-password", "test-api-key", "test-namespace"] {
        assert!(!message.contains(secret));
    }
}

async fn stop(manager: &SimulatorManager, instance: SimulatorInstance) {
    tokio::time::timeout(
        Duration::from_secs(5),
        manager.execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    let listener = tokio::net::TcpListener::bind(instance.bound_address)
        .await
        .expect("Stop releases listener");
    drop(listener);
}

#[tokio::test]
async fn secure_mqtt_mtls_and_wss_roundtrip_rejection_retry_and_stop() {
    for transport in [MqttServerTransport::Tcp, MqttServerTransport::Websocket] {
        let manager = SimulatorManager::with_worker_executable(
            NonZeroUsize::new(1).unwrap(),
            env!("CARGO_BIN_EXE_rustman-sim"),
        );
        let mut profile = SimulatorProfile::loopback(SimulatorKind::Mqtt);
        profile.config = SimulatorConfig::Mqtt(MqttServerConfig {
            tls: Some(Box::new(server_tls())),
            transport,
            username: "test-user".into(),
            password: "test-password".into(),
            ..Default::default()
        });
        let SimulatorResult::Started(instance) = manager
            .execute(SimulatorCommand::Start { profile })
            .await
            .unwrap()
        else {
            unreachable!()
        };
        let endpoint = instance.endpoints[0].uri.clone();
        let origin = format!(
            "{}://{}",
            if transport == MqttServerTransport::Tcp {
                "mqtts"
            } else {
                "https"
            },
            instance.bound_address
        );
        let mut adapter = MqttAdapter::default();
        let id = SessionId::new("secure-mqtt").unwrap();
        let (tx, mut rx) = mpsc::channel(128);
        let config = MqttConnectionConfig {
            tls: Some(material(&origin)),
            url: endpoint,
            client_id: "rustman-secure-test".into(),
            username: "test-user".into(),
            password: "test-password".into(),
            keep_alive_secs: 5,
            clean_session: true,
            last_will: None,
        };
        for failure in 0..3 {
            let mut denied = config.clone();
            match failure {
                0 => denied.tls = None,
                1 => {
                    let tls = denied.tls.as_mut().unwrap();
                    tls.client_certificate_pem = None;
                    tls.client_key_pem = None;
                }
                _ => denied.password = "wrong-password".into(),
            }
            adapter
                .connect(id.clone(), ProtocolConfig::Mqtt(denied), tx.clone())
                .await
                .unwrap();
            rejection(&mut rx).await;
        }
        adapter.disconnect(&id, tx.clone()).await.expect("Stop after terminal rejection succeeds");
        for _ in 0..2 {
            adapter
                .connect(id.clone(), ProtocolConfig::Mqtt(config.clone()), tx.clone())
                .await
                .unwrap();
            next(&mut rx, connected).await;
            adapter
                .execute(
                    &id,
                    ProtocolOperation::MqttSubscribe {
                        topic: "secure/echo".into(),
                        qos: MqttQos::AtLeastOnce,
                    },
                    tx.clone(),
                )
                .await
                .unwrap();
            next(&mut rx, |e| {
                matches!(e, ProtocolEvent::OperationQueued { .. })
            })
            .await;
            adapter
                .execute(
                    &id,
                    ProtocolOperation::MqttPublish {
                        topic: "secure/echo".into(),
                        payload: b"private-payload".to_vec(),
                        qos: MqttQos::AtLeastOnce,
                        retain: false,
                    },
                    tx.clone(),
                )
                .await
                .unwrap();
            next(&mut rx, |e| matches!(e, ProtocolEvent::MqttMessageReceived { topic: destination, payload, .. } if destination == "secure/echo" && payload == b"private-payload")).await;
            adapter.disconnect(&id, tx.clone()).await.unwrap();
        }
        adapter
            .connect(id.clone(), ProtocolConfig::Mqtt(config), tx.clone())
            .await
            .unwrap();
        next(&mut rx, connected).await;
        stop(&manager, instance).await;
        next(&mut rx, |event| {
            matches!(
                event,
                ProtocolEvent::Error { .. }
                    | ProtocolEvent::ConnectionStateChanged {
                        state: ConnectionState::Disconnected | ConnectionState::Reconnecting,
                        ..
                    }
            )
        })
        .await;
        tokio::time::timeout(Duration::from_secs(3), adapter.shutdown(tx))
            .await
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn secure_socketio_fixture_separates_handshake_namespace_and_supports_ack() {
    let manager = SimulatorManager::default();
    let mut traffic = manager.subscribe();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::SocketIo);
    profile.config = SimulatorConfig::SocketIo(SocketIoServerConfig {
        tls: Some(Box::new(server_tls())),
        required_api_key: "test-api-key".into(),
        namespace_token: "test-namespace".into(),
        ..Default::default()
    });
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .unwrap()
    else {
        unreachable!()
    };
    let origin = format!("https://{}", instance.bound_address);
    let mut adapter = SocketIoAdapter::default();
    let id = SessionId::new("secure-socketio").unwrap();
    let (tx, mut rx) = mpsc::channel(128);
    let config = SocketIoConnectionConfig {
        security: HttpSecurityConfig {
            tls: Some(material(&origin)),
            ..Default::default()
        },
        url: format!("{origin}/rustman"),
        path: "/socket.io".into(),
        auth: Some(serde_json::json!({"token":"test-namespace"})),
        headers: vec![("X-API-Key".into(), "test-api-key".into())],
    };
    for failure in 0..4 {
        let mut denied = config.clone();
        match failure {
            0 => denied.security.tls = None,
            1 => {
                let tls = denied.security.tls.as_mut().unwrap();
                tls.client_certificate_pem = None;
                tls.client_key_pem = None;
            }
            2 => denied.headers.clear(),
            _ => denied.auth = Some(serde_json::json!({"token":"wrong"})),
        }
        adapter
            .connect(id.clone(), ProtocolConfig::SocketIo(denied), tx.clone())
            .await
            .unwrap();
        rejection(&mut rx).await;
    }
    for _ in 0..2 {
        adapter
            .connect(
                id.clone(),
                ProtocolConfig::SocketIo(config.clone()),
                tx.clone(),
            )
            .await
            .unwrap();
        next(&mut rx, connected).await;
        for ack in [false, true] {
            let payload = serde_json::json!({"private-payload":true});
            let operation = if ack {
                ProtocolOperation::SocketIoEmitWithAck {
                    event: "message-with-ack".into(),
                    payload,
                    timeout_ms: 3000,
                }
            } else {
                ProtocolOperation::SocketIoEmit {
                    event: "message".into(),
                    payload,
                }
            };
            adapter.execute(&id, operation, tx.clone()).await.unwrap();
            next(&mut rx, |e| matches!(e, ProtocolEvent::SocketIoMessageReceived { destination, payload, .. } if destination.contains(if ack { "ack" } else { "message" }) && String::from_utf8_lossy(payload).contains("private-payload"))).await;
        }
        adapter.disconnect(&id, tx.clone()).await.unwrap();
    }
    adapter
        .connect(id.clone(), ProtocolConfig::SocketIo(config), tx.clone())
        .await
        .unwrap();
    next(&mut rx, connected).await;
    stop(&manager, instance).await;
    tokio::time::timeout(Duration::from_secs(3), adapter.shutdown(tx))
        .await
        .unwrap()
        .unwrap();
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(20), traffic.recv()).await
    {
        if let SimulatorEvent::Traffic { summary, .. } = event {
            for secret in ["test-api-key", "test-namespace", "private-payload"] {
                assert!(!summary.contains(secret));
            }
        }
    }
}
