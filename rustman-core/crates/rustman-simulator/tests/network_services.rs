use std::future::Future;
use std::num::NonZeroUsize;
use std::time::Duration;

use rustman_application::sessions::{NetworkSessionEvents, NetworkSessions, network_sessions};
use rustman_network::{GraphqlAdapter, HttpAdapter, SocketIoAdapter, SseAdapter, WebSocketAdapter};
use rustman_protocol_api::{
    ConnectionState, ExecutionId, GraphqlConnectionConfig, HttpBodyPayload, HttpConnectionConfig,
    HttpMethod, ProtocolCommand, ProtocolConfig, ProtocolEvent, ProtocolKind, ProtocolOperation,
    SessionId, SocketIoConnectionConfig, SseConnectionConfig, WebSocketConnectionConfig,
    WebSocketMessage,
};
use rustman_protocol_runtime::{AdapterRegistration, spawn_protocol_runtime};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::{
    HttpHeaderConfig, HttpResponseConfig, HttpRouteConfig, HttpRouteMethod, HttpServerConfig,
    SimulatorCommand, SimulatorConfig, SimulatorControlPort, SimulatorError, SimulatorEvent,
    SimulatorInstance, SimulatorKind, SimulatorProfile, SimulatorResult,
};

async fn start(kind: SimulatorKind) -> (SimulatorManager, SimulatorInstance) {
    start_profile(SimulatorProfile::loopback(kind)).await
}

async fn start_profile(profile: SimulatorProfile) -> (SimulatorManager, SimulatorInstance) {
    let profile: SimulatorProfile =
        serde_json::from_str(&serde_json::to_string(&profile).unwrap()).unwrap();
    let manager = SimulatorManager::default();
    let result = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .expect("start local service");
    let SimulatorResult::Started(instance) = result else {
        panic!("unexpected start result");
    };
    (manager, instance)
}

async fn stop(manager: &SimulatorManager, instance: SimulatorInstance) {
    assert!(matches!(
        manager
            .execute(SimulatorCommand::Stop {
                simulator_id: instance.id,
            })
            .await
            .expect("stop local service"),
        SimulatorResult::Stopped
    ));
}

async fn matching(
    receiver: &mut NetworkSessionEvents,
    predicate: impl Fn(&ProtocolEvent) -> bool,
) -> ProtocolEvent {
    wait_for(async {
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
}

fn sessions(adapters: Vec<AdapterRegistration>) -> (NetworkSessions, NetworkSessionEvents) {
    let (runtime, events) = spawn_protocol_runtime(adapters);
    network_sessions(runtime, events)
}

async fn wait_until_connected(
    events: &mut NetworkSessionEvents,
    session_id: &SessionId,
    kind: ProtocolKind,
) {
    let event = matching(events, |event| {
        matches!(
            event,
            ProtocolEvent::ConnectionStateChanged {
                session_id: event_session_id,
                kind: event_kind,
                state: ConnectionState::Connected,
            } if event_session_id == session_id && *event_kind == kind
        )
    })
    .await;
    assert!(matches!(
        event,
        ProtocolEvent::ConnectionStateChanged { .. }
    ));
}

async fn disconnect(
    sessions: &NetworkSessions,
    events: &mut NetworkSessionEvents,
    session_id: SessionId,
) {
    sessions
        .send(ProtocolCommand::Disconnect {
            session_id: session_id.clone(),
        })
        .expect("queue protocol disconnect");
    matching(events, |event| {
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

async fn wait_for<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future)
        .await
        .expect("operation timed out")
}

async fn wait_until_stopped(events: &mut NetworkSessionEvents, graphql: bool) {
    wait_for(async {
        while let Some(event) = events.recv().await {
            match event.into_payload() {
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Disconnected | ConnectionState::Reconnecting,
                    ..
                } if !graphql => return,
                ProtocolEvent::ExecutionFinished { .. } if graphql => return,
                _ => {}
            }
        }
        panic!("event stream ended before the service disconnected its client");
    })
    .await;
}

fn endpoint(instance: &SimulatorInstance, name: &str) -> String {
    instance
        .endpoints
        .iter()
        .find(|endpoint| endpoint.name == name)
        .unwrap_or_else(|| panic!("missing {name} endpoint"))
        .uri
        .clone()
}

#[tokio::test]
async fn lifecycle_enforces_capacity_reports_reset_and_releases_the_port() {
    let manager = SimulatorManager::new(NonZeroUsize::new(1).unwrap());
    let mut simulator_events = manager.subscribe();
    let result = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(SimulatorKind::Http),
        })
        .await
        .expect("start local service");
    let SimulatorResult::Started(instance) = result else {
        panic!("unexpected start result");
    };
    assert!(matches!(
        manager
            .execute(SimulatorCommand::Start {
                profile: SimulatorProfile::loopback(SimulatorKind::Sse),
            })
            .await,
        Err(SimulatorError::CapacityReached)
    ));
    assert!(matches!(
        manager
            .execute(SimulatorCommand::Reset {
                simulator_id: instance.id.clone(),
            })
            .await
            .expect("reset local service"),
        SimulatorResult::Reset(_)
    ));
    wait_for(async {
        loop {
            if matches!(
                simulator_events.recv().await,
                Some(SimulatorEvent::Reset { .. })
            ) {
                break;
            }
        }
    })
    .await;
    let address = instance.bound_address;
    stop(&manager, instance).await;
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .expect("stopped simulator releases its listener");
    drop(listener);
}

#[tokio::test]
async fn application_http_session_round_trips_through_local_service() {
    let (manager, instance) = start(SimulatorKind::Http).await;
    let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<HttpAdapter>()]);
    let session_id = SessionId::new("http-simulator").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: session_id.clone(),
            config: ProtocolConfig::Http(HttpConnectionConfig {
                tls: None,
                follow_redirects: true,
                timeout_ms: 2_000,
                store_received_cookies: true,
                http_proxy: None,
                https_proxy: None,
                accept_invalid_certificates: false,
                accept_invalid_hostnames: false,
                max_response_bytes: 1024 * 1024,
            }),
        })
        .expect("queue HTTP connection");
    wait_until_connected(&mut events, &session_id, ProtocolKind::Http).await;
    sessions
        .send(ProtocolCommand::Execute {
            session_id: session_id.clone(),
            execution_id: ExecutionId::new(),
            operation: ProtocolOperation::HttpRequest {
                method: HttpMethod::Post,
                url: endpoint(&instance, "Echo"),
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: HttpBodyPayload::Bytes(br#"{"simulator":true}"#.to_vec()),
            },
        })
        .expect("queue HTTP request");
    let response = matching(&mut events, |event| {
        matches!(event, ProtocolEvent::ResponseReceived { .. })
    })
    .await;
    let ProtocolEvent::ResponseReceived {
        status_code, body, ..
    } = response
    else {
        unreachable!();
    };
    assert_eq!(status_code, 200);
    let body: serde_json::Value = serde_json::from_slice(&body).expect("JSON echo response");
    assert_eq!(body["method"], "POST");
    assert_eq!(body["body"], r#"{"simulator":true}"#);
    disconnect(&sessions, &mut events, session_id).await;
    stop(&manager, instance).await;
}

#[tokio::test]
async fn configurable_http_service_returns_the_defined_route_response() {
    let manager = SimulatorManager::default();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config = SimulatorConfig::Http(HttpServerConfig {
        tls: None,
        routes: vec![HttpRouteConfig {
            name: "Created user".into(),
            enabled: true,
            method: HttpRouteMethod::Post,
            path: "/api/users".into(),
            response: HttpResponseConfig {
                status: 201,
                headers: vec![HttpHeaderConfig {
                    name: "content-type".into(),
                    value: "application/json".into(),
                    enabled: true,
                }],
                body: r#"{"id":42,"name":"Ada"}"#.into(),
                delay_ms: 5,
                ..Default::default()
            },
        }],
    });
    let result = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .expect("start configured HTTP service");
    let SimulatorResult::Started(instance) = result else {
        panic!("unexpected start result");
    };

    let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<HttpAdapter>()]);
    let session_id = SessionId::new("configured-http-simulator").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: session_id.clone(),
            config: ProtocolConfig::Http(HttpConnectionConfig {
                tls: None,
                follow_redirects: true,
                timeout_ms: 2_000,
                store_received_cookies: false,
                http_proxy: None,
                https_proxy: None,
                accept_invalid_certificates: false,
                accept_invalid_hostnames: false,
                max_response_bytes: 1024 * 1024,
            }),
        })
        .expect("queue HTTP connection");
    wait_until_connected(&mut events, &session_id, ProtocolKind::Http).await;
    sessions
        .send(ProtocolCommand::Execute {
            session_id: session_id.clone(),
            execution_id: ExecutionId::new(),
            operation: ProtocolOperation::HttpRequest {
                method: HttpMethod::Post,
                url: endpoint(&instance, "Created user"),
                headers: Vec::new(),
                body: HttpBodyPayload::Bytes(Vec::new()),
            },
        })
        .expect("queue configured HTTP request");
    let response = matching(&mut events, |event| {
        matches!(event, ProtocolEvent::ResponseReceived { .. })
    })
    .await;
    let ProtocolEvent::ResponseReceived {
        status_code,
        headers,
        body,
        ..
    } = response
    else {
        unreachable!();
    };
    assert_eq!(status_code, 201);
    assert_eq!(body, br#"{"id":42,"name":"Ada"}"#);
    let content_types = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .collect::<Vec<_>>();
    assert_eq!(content_types.len(), 1);
    assert_eq!(content_types[0].1, "application/json");
    disconnect(&sessions, &mut events, session_id).await;

    stop(&manager, instance).await;
}

#[tokio::test]
async fn application_websocket_session_echoes_local_service_messages() {
    let (manager, instance) = start(SimulatorKind::WebSocket).await;
    let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<WebSocketAdapter>()]);
    let session_id = SessionId::new("websocket-simulator").unwrap();
    for cycle in 0..2 {
        sessions
            .send(ProtocolCommand::Connect {
                session_id: session_id.clone(),
                config: ProtocolConfig::WebSocket(WebSocketConnectionConfig {
                    security: Default::default(),
                    url: endpoint(&instance, "Echo"),
                    headers: Vec::new(),
                    subprotocols: Vec::new(),
                    timeout_ms: 2_000,
                    accept_invalid_certificates: false,
                    accept_invalid_hostnames: false,
                    max_message_bytes: 1024 * 1024,
                }),
            })
            .expect("queue WebSocket connection");
        wait_until_connected(&mut events, &session_id, ProtocolKind::WebSocket).await;
        sessions
            .send(ProtocolCommand::Execute {
                session_id: session_id.clone(),
                execution_id: ExecutionId::new(),
                operation: ProtocolOperation::WebSocketSend {
                    message: WebSocketMessage::Text("hello from Rustman".into()),
                },
            })
            .expect("queue WebSocket message");
        let message = matching(&mut events, |event| {
            matches!(
                event,
                ProtocolEvent::MessageReceived {
                    kind: ProtocolKind::WebSocket,
                    destination,
                    payload,
                    ..
                } if destination == "text" && payload == b"hello from Rustman"
            )
        })
        .await;
        assert!(matches!(message, ProtocolEvent::MessageReceived { .. }));
        if cycle == 0 {
            disconnect(&sessions, &mut events, session_id.clone()).await;
        } else {
            wait_for(stop(&manager, instance.clone())).await;
            wait_until_stopped(&mut events, false).await;
        }
    }
}

#[tokio::test]
async fn application_sse_session_receives_named_local_service_events() {
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Sse);
    profile.config = SimulatorConfig::Sse(rustman_simulator_api::SseServerConfig {
        event: "update".into(),
        message: "Configured event".into(),
        required_authorization: String::new(),
        count: 100,
        interval_ms: 100,
    });
    let (manager, instance) = start_profile(profile).await;
    let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<SseAdapter>()]);
    let session_id = SessionId::new("sse-simulator").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: session_id.clone(),
            config: ProtocolConfig::Sse(SseConnectionConfig {
                security: Default::default(),
                url: endpoint(&instance, "Event stream"),
                event_type: "update".into(),
                headers: Default::default(),
            }),
        })
        .expect("queue SSE connection");
    wait_until_connected(&mut events, &session_id, ProtocolKind::Sse).await;
    let message = matching(&mut events, |event| {
        matches!(
            event,
            ProtocolEvent::MessageReceived {
                kind: ProtocolKind::Sse,
                destination,
                payload,
                ..
            } if destination == "update" && payload.starts_with(b"Configured event")
        )
    })
    .await;
    assert!(matches!(message, ProtocolEvent::MessageReceived { .. }));
    wait_for(stop(&manager, instance)).await;
    wait_until_stopped(&mut events, false).await;
    disconnect(&sessions, &mut events, session_id.clone()).await;
}

#[tokio::test]
async fn sse_authenticated_fixture_rejects_credentials_and_reauthenticates_on_retry() {
    use rustman_application::{
        domain::request::{HeaderAuthKind, SecretInput, SseDefinition},
        environment::{DynamicValues, TemplateContext},
        stream_preparation::prepare_sse_connection,
    };
    for (kind, expected) in [
        (HeaderAuthKind::Basic, "Basic ZGVtbzpzZWNyZXQ="),
        (HeaderAuthKind::Bearer, "Bearer fixture-token"),
    ] {
        let mut profile = SimulatorProfile::loopback(SimulatorKind::Sse);
        profile.config = SimulatorConfig::Sse(rustman_simulator_api::SseServerConfig {
            count: 1,
            interval_ms: 10,
            required_authorization: expected.into(),
            ..Default::default()
        });
        assert!(!format!("{:?}", profile.config).contains(expected));
        let (manager, instance) = start_profile(profile).await;
        let context = TemplateContext::capture(
            [("credential", "fixture-token")],
            DynamicValues {
                now: String::new(),
                timestamp: String::new(),
                uuid_v4: String::new(),
                uuid_v7: String::new(),
            },
        );
        let mut draft = SseDefinition {
            url: endpoint(&instance, "Event stream"),
            event_type: "message".into(),
            ..Default::default()
        };
        let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<SseAdapter>()]);
        let id = SessionId::new("authenticated-sse").unwrap();
        for supplied in [None, Some("Bearer invalid-credential")] {
            let mut config = prepare_sse_connection(&draft, &[], &context).unwrap();
            if let Some(supplied) = supplied {
                config
                    .headers
                    .push(("Authorization".into(), supplied.into()));
            }
            sessions
                .send(ProtocolCommand::Connect {
                    session_id: id.clone(),
                    config: ProtocolConfig::Sse(config),
                })
                .unwrap();
            let error = matching(&mut events, |event| {
                matches!(event, ProtocolEvent::Error { .. })
            })
            .await;
            let ProtocolEvent::Error {
                message,
                will_retry,
                ..
            } = error
            else {
                unreachable!()
            };
            assert!(message.contains("401") && !message.contains("credential"));
            assert!(!will_retry);
            matching(&mut events, |event| {
                matches!(
                    event,
                    ProtocolEvent::ConnectionStateChanged {
                        state: ConnectionState::Disconnected,
                        ..
                    }
                )
            })
            .await;
        }
        draft.options.auth.kind = kind;
        draft.options.auth.username = "demo".into();
        draft.options.auth.password = SecretInput::Known("secret".into());
        draft.options.auth.token = SecretInput::Known("{{credential}}".into());
        let config = prepare_sse_connection(&draft, &[], &context).unwrap();
        assert!(!format!("{config:?}").contains(expected));
        sessions
            .send(ProtocolCommand::Connect {
                session_id: id.clone(),
                config: ProtocolConfig::Sse(config),
            })
            .unwrap();
        let mut received = Vec::new();
        wait_for(async {
            while received.len() < 2 {
                match events.recv().await.unwrap().into_payload() {
                    ProtocolEvent::MessageReceived { payload, .. } => {
                        received.push(String::from_utf8(payload).unwrap())
                    }
                    ProtocolEvent::Error { will_retry, .. } => assert!(will_retry),
                    _ => {}
                }
            }
        })
        .await;
        assert!(received[0].contains("sequence=1"));
        assert!(received[1].contains("sequence=2"));
        disconnect(&sessions, &mut events, id).await;
        stop(&manager, instance).await;
    }
}

#[tokio::test]
async fn application_graphql_session_queries_and_subscribes_to_local_service() {
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Graphql);
    profile.config = SimulatorConfig::Graphql(rustman_simulator_api::GraphqlServerConfig {
        default_name: "Configured".into(),
        initial_counter: 42,
        count: 100,
        interval_ms: 100,
        ..Default::default()
    });
    let (manager, instance) = start_profile(profile).await;
    let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<GraphqlAdapter>()]);
    let session_id = SessionId::new("graphql-simulator").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: session_id.clone(),
            config: ProtocolConfig::Graphql(GraphqlConnectionConfig {
                connection_init: None,
                security: Default::default(),
                operation_timeout_ms: 30_000,
                url: endpoint(&instance, "GraphQL endpoint"),
                headers: Vec::new(),
            }),
        })
        .expect("queue GraphQL connection");
    wait_until_connected(&mut events, &session_id, ProtocolKind::Graphql).await;
    let schema = matching(&mut events, |event| {
        matches!(event, ProtocolEvent::SchemaReceived { .. })
    })
    .await;
    assert!(matches!(schema, ProtocolEvent::SchemaReceived { .. }));

    sessions
        .send(ProtocolCommand::Execute {
            session_id: session_id.clone(),
            execution_id: ExecutionId::new(),
            operation: ProtocolOperation::GraphqlQuery { connection: None,
                query: "query Greeting($name: String) { hello(name: $name) defaultHello: hello counter }".into(),
                variables: serde_json::json!({ "name": "Tester" }),
                operation_name: Some("Greeting".into()),
                headers: Vec::new(),
            },
        })
        .expect("queue GraphQL query");
    let response = matching(&mut events, |event| {
        matches!(event, ProtocolEvent::ResponseReceived { .. })
    })
    .await;
    let ProtocolEvent::ResponseReceived {
        status_code, body, ..
    } = response
    else {
        unreachable!();
    };
    assert_eq!(status_code, 200);
    let body: serde_json::Value = serde_json::from_slice(&body).expect("GraphQL JSON response");
    assert_eq!(body["data"]["hello"], "Hello, Tester!");
    assert_eq!(body["data"]["counter"], 42);
    assert_eq!(body["data"]["defaultHello"], "Hello, Configured!");

    matching(&mut events, |event| {
        matches!(event, ProtocolEvent::ExecutionFinished { .. })
    })
    .await;
    sessions
        .send(ProtocolCommand::Execute {
            session_id: session_id.clone(),
            execution_id: ExecutionId::new(),
            operation: ProtocolOperation::GraphqlSubscription {
                connection: None,
                query: "subscription LocalTicks { ticks { sequence message } }".into(),
                variables: serde_json::json!({}),
                operation_name: Some("LocalTicks".into()),
                headers: Vec::new(),
            },
        })
        .expect("queue GraphQL subscription");
    let message = matching(&mut events, |event| {
        matches!(
            event,
            ProtocolEvent::MessageReceived {
                kind: ProtocolKind::Graphql,
                destination,
                payload,
                ..
            } if destination == "LocalTicks" && payload.windows(14).any(|window| window == b"Rustman tick 1")
        )
    })
    .await;
    assert!(matches!(message, ProtocolEvent::MessageReceived { .. }));
    wait_for(stop(&manager, instance)).await;
    wait_until_stopped(&mut events, true).await;
}

#[tokio::test]
async fn application_socketio_session_echoes_local_service_events() {
    let mut profile = SimulatorProfile::loopback(SimulatorKind::SocketIo);
    profile.config = SimulatorConfig::SocketIo(rustman_simulator_api::SocketIoServerConfig {
        namespace: "/custom".into(),
        echo_event: "custom-echo".into(),
        ack_event: "custom-ack".into(),
        ..Default::default()
    });
    let (manager, instance) = start_profile(profile).await;
    let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<SocketIoAdapter>()]);
    let session_id = SessionId::new("socketio-simulator").unwrap();
    for cycle in 0..2 {
        sessions
            .send(ProtocolCommand::Connect {
                session_id: session_id.clone(),
                config: ProtocolConfig::SocketIo(SocketIoConnectionConfig {
                    security: Default::default(),
                    url: endpoint(&instance, "Rustman namespace"),
                    path: "socket.io".into(),
                    auth: None,
                    headers: Vec::new(),
                }),
            })
            .expect("queue Socket.IO connection");
        wait_until_connected(&mut events, &session_id, ProtocolKind::SocketIo).await;
        sessions
            .send(ProtocolCommand::Execute {
                session_id: session_id.clone(),
                execution_id: ExecutionId::new(),
                operation: ProtocolOperation::SocketIoEmit {
                    event: "custom-echo".into(),
                    payload: serde_json::json!({ "message": "hello from Rustman" }),
                },
            })
            .expect("queue Socket.IO event");
        let message = matching(&mut events, |event| {
        matches!(
            event,
            ProtocolEvent::SocketIoMessageReceived {
                kind: ProtocolKind::SocketIo,
                destination,
                payload,
                ..
            } if destination == "custom-echo" && payload.windows(18).any(|window| window == b"hello from Rustman")
        )
    })
    .await;
        assert!(matches!(message, ProtocolEvent::SocketIoMessageReceived { .. }));
        if cycle == 0 {
            disconnect(&sessions, &mut events, session_id.clone()).await;
        } else {
            wait_for(stop(&manager, instance.clone())).await;
            wait_until_stopped(&mut events, false).await;
            disconnect(&sessions, &mut events, session_id.clone()).await;
        }
    }
}

#[tokio::test]
async fn configured_websocket_push_honors_message_count_and_closes() {
    let mut profile = SimulatorProfile::loopback(SimulatorKind::WebSocket);
    profile.config = SimulatorConfig::WebSocket(rustman_simulator_api::WebSocketServerConfig {
        message: "Configured push".into(),
        count: 2,
        interval_ms: 10,
    });
    let (manager, instance) = start_profile(profile).await;
    let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<WebSocketAdapter>()]);
    let session_id = SessionId::new("configured-push").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: session_id.clone(),
            config: ProtocolConfig::WebSocket(WebSocketConnectionConfig {
                security: Default::default(),
                url: endpoint(&instance, "Server push"),
                headers: vec![],
                subprotocols: vec![],
                timeout_ms: 2000,
                accept_invalid_certificates: false,
                accept_invalid_hostnames: false,
                max_message_bytes: 1024 * 1024,
            }),
        })
        .unwrap();
    wait_until_connected(&mut events, &session_id, ProtocolKind::WebSocket).await;
    for sequence in 1..=2 {
        let message = matching(&mut events, |event| {
            matches!(event, ProtocolEvent::MessageReceived { .. })
        })
        .await;
        let ProtocolEvent::MessageReceived { payload, .. } = message else {
            unreachable!()
        };
        assert_eq!(payload, format!("Configured push {sequence}").into_bytes());
    }
    // Any third payload is a configuration failure, not an event to silently skip.
    let terminal = matching(&mut events, |event| {
        matches!(
            event,
            ProtocolEvent::MessageReceived { destination, .. } if destination != "close"
        ) || matches!(
            event,
            ProtocolEvent::ConnectionStateChanged {
                state: ConnectionState::Disconnected,
                ..
            }
        )
    })
    .await;
    assert!(matches!(
        terminal,
        ProtocolEvent::ConnectionStateChanged {
            state: ConnectionState::Disconnected,
            ..
        }
    ));
    stop(&manager, instance).await;
}

#[tokio::test]
async fn socketio_acknowledgement_roundtrip_timeout_and_retry() {
    let (manager, instance) = start(SimulatorKind::SocketIo).await;
    let (sessions, mut events) = sessions(vec![AdapterRegistration::of::<SocketIoAdapter>()]);
    let session_id = SessionId::new("socketio-ack-acceptance").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: session_id.clone(),
            config: ProtocolConfig::SocketIo(SocketIoConnectionConfig {
                security: Default::default(),
                url: endpoint(&instance, "Rustman namespace"),
                path: "/socket.io".into(),
                auth: None,
                headers: Vec::new(),
            }),
        })
        .unwrap();
    wait_until_connected(&mut events, &session_id, ProtocolKind::SocketIo).await;

    for event in ["message-with-ack", "echo", "message-with-ack"] {
        sessions
            .send(ProtocolCommand::Execute {
                session_id: session_id.clone(),
                execution_id: ExecutionId::new(),
                operation: ProtocolOperation::SocketIoEmitWithAck {
                    event: event.into(),
                    payload: serde_json::json!({"accepted": true, "value": 42}),
                    timeout_ms: 250,
                },
            })
            .unwrap();
        if event == "echo" {
            matching(&mut events, |event| {
                matches!(event,
                    ProtocolEvent::ExecutionFinished {
                        outcome: rustman_protocol_api::ExecutionOutcome::Failed(message), ..
                    } if message.contains("acknowledgement timed out")
                )
            })
            .await;
            wait_until_connected(&mut events, &session_id, ProtocolKind::SocketIo).await;
        } else {
            let message = matching(&mut events, |event| matches!(event,
                ProtocolEvent::SocketIoMessageReceived { destination, .. } if destination == "message-with-ack (ack)"
            )).await;
            let ProtocolEvent::SocketIoMessageReceived { payload, .. } = message else {
                unreachable!()
            };
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
                serde_json::json!([{"accepted": true, "value": 42}])
            );
        }
    }
    let canceled_execution = ExecutionId::new();
    sessions
        .send(ProtocolCommand::Execute {
            session_id: session_id.clone(),
            execution_id: canceled_execution,
            operation: ProtocolOperation::SocketIoEmitWithAck {
                event: "echo".into(),
                payload: serde_json::json!("cancel pending ack"),
                timeout_ms: 30_000,
            },
        })
        .unwrap();
    matching(&mut events, |event| {
        matches!(event,
            ProtocolEvent::SocketIoMessageReceived { destination, .. } if destination == "echo"
        )
    })
    .await;
    sessions
        .send(ProtocolCommand::CancelOperation {
            session_id: session_id.clone(),
            execution_id: canceled_execution,
        })
        .unwrap();
    matching(&mut events, |event| matches!(event,
        ProtocolEvent::ExecutionFinished { execution_id, outcome: rustman_protocol_api::ExecutionOutcome::Canceled, .. }
        if *execution_id == canceled_execution
    )).await;
    wait_until_connected(&mut events, &session_id, ProtocolKind::SocketIo).await;
    disconnect(&sessions, &mut events, session_id).await;
    stop(&manager, instance).await;
}
