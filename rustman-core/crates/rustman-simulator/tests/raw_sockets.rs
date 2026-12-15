use rustman_application::sessions::{network_sessions, NetworkSessionEvents, NetworkSessions};
use rustman_network::{TcpAdapter, UdpAdapter};
use rustman_protocol_api::*;
use rustman_protocol_runtime::{spawn_protocol_runtime, AdapterRegistration};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn raw_socket_request_environments_reach_independent_servers() {
    use rustman_application::{
        domain::request::InputRow,
        environment::{DynamicValues, TemplateContext},
        sockets::{
            prepare_socket_connection, prepare_socket_operation, SocketDraft, SocketEncoding,
        },
    };
    for udp in [false, true] {
        let (runtime, source) = spawn_protocol_runtime(vec![
            AdapterRegistration::of::<TcpAdapter>(),
            AdapterRegistration::of::<UdpAdapter>(),
        ]);
        let (sessions, mut events) = network_sessions(runtime, source);
        let draft = SocketDraft {
            address: "{{endpoint}}".into(),
            payload: "{{bytes}}".into(),
            encoding: SocketEncoding::Hex,
            ..Default::default()
        };
        for reply in ["41", "42"] {
            let (manager, instance) = start(
                udp,
                SocketServerConfig {
                    response_mode: "fixed".into(),
                    response_hex: reply.into(),
                    ..Default::default()
                },
            )
            .await;
            let address = instance.bound_address.to_string();
            let context = TemplateContext::capture(
                [("endpoint", address.as_str()), ("bytes", "dead")],
                DynamicValues {
                    now: "fixed".into(),
                    timestamp: "0".into(),
                    uuid_v4: "v4".into(),
                    uuid_v7: "v7".into(),
                },
            );
            let variables = vec![InputRow {
                key: "bytes".into(),
                value: "00ff".into(),
                enabled: true,
            }];
            let id = SessionId::new(format!("request-{udp}-{reply}")).unwrap();
            sessions
                .send(ProtocolCommand::Connect {
                    session_id: id.clone(),
                    config: prepare_socket_connection(&draft, udp, &context, &variables).unwrap(),
                })
                .unwrap();
            next(&mut events, |event| matches!(event, ProtocolEvent::ConnectionStateChanged { session_id, state: ConnectionState::Connected, .. } if session_id == &id)).await;
            let operation = prepare_socket_operation(&draft, udp, &context, &variables).unwrap();
            match &operation {
                ProtocolOperation::TcpSend { payload }
                | ProtocolOperation::UdpSend { payload, .. } => assert_eq!(payload, &[0, 255]),
                _ => panic!("socket operation"),
            }
            sessions
                .send(ProtocolCommand::Execute {
                    session_id: id.clone(),
                    execution_id: ExecutionId::new(),
                    operation,
                })
                .unwrap();
            let received = next(&mut events, |event| matches!(event, ProtocolEvent::MessageReceived { session_id, .. } if session_id == &id)).await;
            let ProtocolEvent::MessageReceived { payload, .. } = received else {
                unreachable!()
            };
            assert_eq!(payload, if reply == "41" { b"A" } else { b"B" });
            assert_eq!(draft.address, "{{endpoint}}");
            assert_eq!(draft.payload, "{{bytes}}");
            sessions
                .send(ProtocolCommand::Disconnect {
                    session_id: id.clone(),
                })
                .unwrap();
            next(&mut events, |event| matches!(event, ProtocolEvent::ConnectionStateChanged { session_id, state: ConnectionState::Disconnected, .. } if session_id == &id)).await;
            manager
                .execute(SimulatorCommand::Stop {
                    simulator_id: instance.id,
                })
                .await
                .unwrap();
        }
        sessions.send(ProtocolCommand::Shutdown).unwrap();
    }
}

async fn start(udp: bool, config: SocketServerConfig) -> (SimulatorManager, SimulatorInstance) {
    let manager = SimulatorManager::default();
    let mut profile = SimulatorProfile::loopback(if udp {
        SimulatorKind::Udp
    } else {
        SimulatorKind::Tcp
    });
    profile.config = if udp {
        SimulatorConfig::Udp(config)
    } else {
        SimulatorConfig::Tcp(config)
    };
    let profile = serde_json::from_str(&serde_json::to_string(&profile).unwrap()).unwrap();
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .unwrap()
    else {
        panic!("start result");
    };
    (manager, instance)
}

async fn next(
    events: &mut NetworkSessionEvents,
    predicate: impl Fn(&ProtocolEvent) -> bool,
) -> ProtocolEvent {
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(event) = events.recv().await {
            let event = event.into_payload();
            if predicate(&event) {
                return event;
            }
            if let ProtocolEvent::Error { message, .. } = event {
                panic!("{message}");
            }
            if let ProtocolEvent::ExecutionFinished {
                outcome: ExecutionOutcome::Failed(message),
                ..
            } = event
            {
                panic!("Send failed: {message}");
            }
        }
        panic!("event stream ended")
    })
    .await
    .expect("bounded event wait")
}

async fn connect(udp: bool, address: String) -> (NetworkSessions, NetworkSessionEvents, SessionId) {
    let (runtime, events) = spawn_protocol_runtime(vec![
        AdapterRegistration::of::<TcpAdapter>(),
        AdapterRegistration::of::<UdpAdapter>(),
    ]);
    let (sessions, mut events) = network_sessions(runtime, events);
    let id = SessionId::new("socket-acceptance").unwrap();
    let config = if udp {
        ProtocolConfig::Udp(UdpConnectionConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            timeout_ms: 1000,
        })
    } else {
        ProtocolConfig::Tcp(TcpConnectionConfig {
            address,
            timeout_ms: 1000,
        })
    };
    sessions
        .send(ProtocolCommand::Connect {
            session_id: id.clone(),
            config,
        })
        .unwrap();
    next(&mut events, |event| {
        matches!(
            event,
            ProtocolEvent::ConnectionStateChanged {
                state: ConnectionState::Connected,
                ..
            }
        )
    })
    .await;
    (sessions, events, id)
}

async fn stop(
    sessions: NetworkSessions,
    mut events: NetworkSessionEvents,
    id: SessionId,
    manager: SimulatorManager,
    instance: SimulatorInstance,
) {
    sessions
        .send(ProtocolCommand::Disconnect { session_id: id })
        .unwrap();
    next(&mut events, |event| {
        matches!(
            event,
            ProtocolEvent::ConnectionStateChanged {
                state: ConnectionState::Disconnected,
                ..
            }
        )
    })
    .await;
    sessions.send(ProtocolCommand::Shutdown).unwrap();
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        })
        .await
        .unwrap();
    // Stopping releases the exact bound port immediately, including all TCP peers.
    if instance.profile.kind == SimulatorKind::Udp {
        tokio::net::UdpSocket::bind(instance.bound_address)
            .await
            .unwrap();
    } else {
        tokio::net::TcpListener::bind(instance.bound_address)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn raw_tcp_binary_echo_reassembles_stream_fragments() {
    let (manager, instance) = start(false, SocketServerConfig::default()).await;
    let (sessions, mut events, id) = connect(false, instance.bound_address.to_string()).await;
    let bytes: Vec<u8> = (0..200_000).map(|i| (i % 256) as u8).collect();
    let execution_id = ExecutionId::new();
    sessions
        .send(ProtocolCommand::Execute {
            session_id: id.clone(),
            execution_id,
            operation: ProtocolOperation::TcpSend {
                payload: bytes.clone(),
            },
        })
        .unwrap();
    let mut received = Vec::new();
    while received.len() < bytes.len() {
        if let ProtocolEvent::MessageReceived {
            payload,
            destination,
            kind,
            ..
        } = next(&mut events, |e| {
            matches!(e, ProtocolEvent::MessageReceived { .. })
        })
        .await
        {
            assert_eq!(destination, instance.bound_address.to_string());
            assert_eq!(kind, ProtocolKind::Tcp);
            received.extend(payload);
        }
    }
    assert_eq!(received, bytes);
    stop(sessions, events, id, manager, instance).await;
}

#[tokio::test]
async fn raw_udp_keeps_datagram_boundaries_binary_empty_and_sender() {
    let (manager, instance) = start(true, SocketServerConfig::default()).await;
    let (sessions, mut events, id) = connect(true, String::new()).await;
    for bytes in [vec![0, 255, 128, 65], Vec::new(), vec![77; 8192]] {
        sessions
            .send(ProtocolCommand::Execute {
                session_id: id.clone(),
                execution_id: ExecutionId::new(),
                operation: ProtocolOperation::UdpSend {
                    destination: instance.bound_address.to_string(),
                    payload: bytes.clone(),
                },
            })
            .unwrap();
        let ProtocolEvent::MessageReceived {
            payload,
            destination,
            ..
        } = next(&mut events, |e| {
            matches!(e, ProtocolEvent::MessageReceived { .. })
        })
        .await
        else {
            unreachable!()
        };
        assert_eq!(payload, bytes);
        assert_eq!(destination, instance.bound_address.to_string());
    }
    stop(sessions, events, id, manager, instance).await;
}

#[tokio::test]
async fn raw_socket_fixed_response_delay_and_shutdown_are_bounded() {
    for udp in [false, true] {
        let config = SocketServerConfig {
            response_mode: "fixed".into(),
            response_hex: "00 ff 41".into(),
            delay_ms: 35,
            ..Default::default()
        };
        let (manager, instance) = start(udp, config).await;
        let (sessions, mut events, id) = connect(udp, instance.bound_address.to_string()).await;
        let operation = if udp {
            ProtocolOperation::UdpSend {
                destination: instance.bound_address.to_string(),
                payload: b"hello".to_vec(),
            }
        } else {
            ProtocolOperation::TcpSend {
                payload: b"hello".to_vec(),
            }
        };
        let before = std::time::Instant::now();
        sessions
            .send(ProtocolCommand::Execute {
                session_id: id.clone(),
                execution_id: ExecutionId::new(),
                operation,
            })
            .unwrap();
        let ProtocolEvent::MessageReceived { payload, .. } = next(&mut events, |e| {
            matches!(e, ProtocolEvent::MessageReceived { .. })
        })
        .await
        else {
            unreachable!()
        };
        assert_eq!(payload, [0, 255, 65]);
        assert!(before.elapsed() >= Duration::from_millis(30));
        stop(sessions, events, id, manager, instance).await;
    }
}

#[tokio::test]
async fn raw_tcp_service_stop_closes_existing_clients_and_delay() {
    let (manager, instance) = start(
        false,
        SocketServerConfig {
            delay_ms: 30_000,
            ..Default::default()
        },
    )
    .await;
    let mut socket = tokio::net::TcpStream::connect(instance.bound_address)
        .await
        .unwrap();
    socket.write_all(b"stop during delay").await.unwrap();
    tokio::time::timeout(
        Duration::from_secs(1),
        manager.execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(1), socket.read(&mut [0; 8]))
        .await
        .unwrap();
    assert!(matches!(result, Ok(0) | Err(_)));
}

#[tokio::test]
async fn raw_socket_bind_conflicts_and_limits_are_explicit() {
    for udp in [false, true] {
        let (manager, instance) = start(udp, SocketServerConfig::default()).await;
        let mut conflict = instance.profile.clone();
        conflict.bind = instance.bound_address;
        assert!(manager
            .execute(SimulatorCommand::Start { profile: conflict })
            .await
            .is_err());
        manager.execute(SimulatorCommand::Shutdown).await.unwrap();
    }
    assert!(UdpAdapter::default()
        .validate_operation(&ProtocolOperation::UdpSend {
            destination: "127.0.0.1:9".into(),
            payload: vec![0; MAX_UDP_DATAGRAM_BYTES + 1]
        })
        .is_err());
    assert!(TcpAdapter::default()
        .validate_operation(&ProtocolOperation::TcpSend {
            payload: vec![0; MAX_TCP_SEND_BYTES + 1]
        })
        .is_err());
    assert!(SocketServerConfig {
        response_hex: "bad hex".into(),
        ..Default::default()
    }
    .validate()
    .is_err());
}

#[tokio::test]
async fn raw_tcp_peer_list_and_connection_limit_follow_real_connections() {
    let (manager, instance) = start(
        false,
        SocketServerConfig {
            max_connections: 1,
            ..Default::default()
        },
    )
    .await;
    let mut events = manager.subscribe();
    let first = tokio::net::TcpStream::connect(instance.bound_address)
        .await
        .unwrap();
    let peer = first.local_addr().unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if let Some(SimulatorEvent::PeersChanged { peers, .. }) = events.recv().await {
                assert_eq!(peers, vec![peer]);
                break;
            }
        }
    })
    .await
    .unwrap();
    let mut second = tokio::net::TcpStream::connect(instance.bound_address)
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(1), second.read(&mut [0; 1]))
        .await
        .unwrap();
    assert!(matches!(result, Ok(0) | Err(_)));
    drop(first);
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if let Some(SimulatorEvent::PeersChanged { peers, .. }) = events.recv().await {
                if peers.is_empty() {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}

#[tokio::test]
async fn raw_tcp_disconnect_interrupts_saturated_incoming_traffic() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let peer = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let bytes = vec![1; 16 * 1024];
        while socket.write_all(&bytes).await.is_ok() {}
    });
    let (sessions, mut events, id) = connect(false, address.to_string()).await;
    // Leave bounded event queues undrained while the peer continuously writes.
    tokio::time::sleep(Duration::from_millis(50)).await;
    sessions
        .send(ProtocolCommand::Disconnect { session_id: id })
        .unwrap();
    next(&mut events, |event| {
        matches!(
            event,
            ProtocolEvent::ConnectionStateChanged {
                state: ConnectionState::Disconnected,
                ..
            }
        )
    })
    .await;
    tokio::time::timeout(Duration::from_secs(2), peer)
        .await
        .unwrap()
        .unwrap();
    sessions.send(ProtocolCommand::Shutdown).unwrap();
}
