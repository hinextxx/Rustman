use std::time::Duration;

use rustman_application::sessions::{network_sessions, NetworkSessionEvents};
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use rustman_network::{GraphqlAdapter, SseAdapter};
use rustman_protocol_api::*;
use rustman_protocol_runtime::{spawn_protocol_runtime, AdapterRegistration};

async fn until(
    events: &mut NetworkSessionEvents,
    predicate: impl Fn(&ProtocolEvent) -> bool,
) -> ProtocolEvent {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let event = events
                .recv()
                .await
                .expect("application event stream")
                .into_payload();
            if predicate(&event) {
                return event;
            }
            if let ProtocolEvent::Error { message, .. } = event {
                panic!("unexpected transport error: {message}");
            }
        }
    })
    .await
    .expect("application event deadline")
}

#[tokio::test]
async fn application_graphql_connect_query_and_disconnect_use_the_real_adapter() {
    let server = LocalHttpServer::spawn(2, |_, request| {
        assert!(String::from_utf8_lossy(request).starts_with("POST /graphql HTTP/1.1"));
        LocalHttpResponse::json(
            if String::from_utf8_lossy(request).contains("IntrospectionQuery") {
                r#"{"data":{"__schema":{"queryType":{"name":"Query"},"types":[]}}}"#
            } else {
                r#"{"data":{"hello":"application"}}"#
            },
        )
    })
    .await;
    let (runtime, source) =
        spawn_protocol_runtime(vec![AdapterRegistration::of::<GraphqlAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, source);
    let id = SessionId::new("graphql-view").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: id.clone(),
            config: ProtocolConfig::Graphql(GraphqlConnectionConfig { connection_init: None, security: Default::default(),
                operation_timeout_ms: 30_000,
                url: server.url("graphql"),
                headers: vec![],
            }),
        })
        .unwrap();
    until(&mut events, |event| {
        matches!(event, ProtocolEvent::SchemaReceived { .. })
    })
    .await;
    assert_eq!(
        sessions.snapshot(&id).unwrap().state,
        ConnectionState::Connected
    );
    sessions
        .send(ProtocolCommand::Execute {
            execution_id: rustman_protocol_api::ExecutionId::new(),
            session_id: id.clone(),
            operation: ProtocolOperation::GraphqlQuery { connection: None,
                query: "query Hello { hello }".into(),
                variables: serde_json::json!({}),
                operation_name: None,
                headers: vec![],
            },
        })
        .unwrap();
    let result = until(&mut events, |event| {
        matches!(event, ProtocolEvent::ResponseReceived { .. })
    })
    .await;
    assert!(
        matches!(result, ProtocolEvent::ResponseReceived { session_id, status_code: 200, body, .. } if session_id == id && serde_json::from_slice::<serde_json::Value>(&body).unwrap()["data"]["hello"] == "application")
    );
    sessions
        .send(ProtocolCommand::Disconnect {
            session_id: id.clone(),
        })
        .unwrap();
    until(&mut events, |event| {
        matches!(
            event,
            ProtocolEvent::ConnectionStateChanged {
                state: ConnectionState::Disconnected,
                ..
            }
        )
    })
    .await;
    assert_eq!(
        sessions.snapshot(&id).unwrap().state,
        ConnectionState::Disconnected
    );
    server.abort();
}

#[tokio::test]
async fn application_sse_reconnects_with_the_same_view_identity() {
    let server = LocalHttpServer::spawn(2, |index, _| {
        LocalHttpResponse::raw(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: keep-alive\r\n\r\nevent: update\ndata: {index}\n\n").into_bytes()).hold_open(Duration::from_millis(50))
    }).await;
    let (runtime, source) = spawn_protocol_runtime(vec![AdapterRegistration::of::<SseAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, source);
    let id = SessionId::new("sse-view").unwrap();
    for expected in ["0", "1"] {
        sessions
            .send(ProtocolCommand::Connect {
                session_id: id.clone(),
                config: ProtocolConfig::Sse(SseConnectionConfig { security: Default::default(),
                    url: server.url("events"),
                    event_type: "update".into(),
                    headers: Default::default(),
                }),
            })
            .unwrap();
        let result = until(&mut events, |event| {
            matches!(event, ProtocolEvent::MessageReceived { .. })
        })
        .await;
        assert!(
            matches!(result, ProtocolEvent::MessageReceived { session_id, payload, .. } if session_id == id && payload == expected.as_bytes())
        );
        sessions
            .send(ProtocolCommand::Disconnect {
                session_id: id.clone(),
            })
            .unwrap();
        until(&mut events, |event| {
            matches!(
                event,
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Disconnected,
                    ..
                }
            )
        })
        .await;
        assert_eq!(
            sessions.snapshot(&id).unwrap().state,
            ConnectionState::Disconnected
        );
    }
    server.abort();
}

#[tokio::test]
async fn invalid_endpoint_is_rejected_without_pending_ui_state() {
    let (runtime, source) = spawn_protocol_runtime(vec![AdapterRegistration::of::<SseAdapter>()]);
    let (sessions, _events) = network_sessions(runtime, source);
    let id = SessionId::new("sse-view").unwrap();
    assert!(matches!(
        sessions.send(ProtocolCommand::Connect {
            session_id: id.clone(),
            config: ProtocolConfig::Sse(SseConnectionConfig { security: Default::default(),
                url: String::new(),
                event_type: String::new(),
                headers: Default::default(),
            })
        }),
        Err(ProtocolError::InvalidConfiguration(_))
    ));
    assert!(sessions.snapshot(&id).is_none());
}

#[tokio::test]
async fn application_graphql_cancel_then_rerun_keeps_only_the_new_response() {
    use rustman_application::sessions::NetworkExecutionState;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let received = Arc::new(AtomicBool::new(false));
    let received_in_server = received.clone();
    let server = LocalHttpServer::spawn(3, move |_, request| {
        let request = String::from_utf8_lossy(request);
        if request.contains("IntrospectionQuery") {
            LocalHttpResponse::json(r#"{"data":{"__schema":{"types":[]}}}"#)
        } else if request.contains("Slow") {
            received_in_server.store(true, Ordering::Release);
            LocalHttpResponse::json(r#"{"data":{"value":"stale"}}"#)
                .delay(Duration::from_millis(200))
        } else {
            LocalHttpResponse::json(r#"{"data":{"value":"current"}}"#)
        }
    })
    .await;
    let (runtime, source) =
        spawn_protocol_runtime(vec![AdapterRegistration::of::<GraphqlAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, source);
    let session_id = SessionId::new("graphql-rerun").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: session_id.clone(),
            config: ProtocolConfig::Graphql(GraphqlConnectionConfig { connection_init: None, security: Default::default(),
                operation_timeout_ms: 30_000,
                url: server.url("graphql"),
                headers: vec![],
            }),
        })
        .unwrap();
    until(&mut events, |event| {
        matches!(event, ProtocolEvent::SchemaReceived { .. })
    })
    .await;
    let execute = |execution_id, query: &str| ProtocolCommand::Execute {
        session_id: session_id.clone(),
        execution_id,
        operation: ProtocolOperation::GraphqlQuery { connection: None,
            query: query.into(),
            variables: serde_json::json!({}),
            operation_name: None,
            headers: vec![],
        },
    };
    let old_id = ExecutionId::new();
    sessions
        .send(execute(old_id, "query Slow { value }"))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while !received.load(Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("slow request reached the server");
    sessions.cancel_current_execution(&session_id).unwrap();
    let terminal = until(&mut events, |event| {
        matches!(event, ProtocolEvent::ExecutionFinished { .. })
    })
    .await;
    assert!(
        matches!(terminal, ProtocolEvent::ExecutionFinished { execution_id, outcome: ExecutionOutcome::Canceled, .. } if execution_id == old_id)
    );
    let current_id = ExecutionId::new();
    sessions
        .send(execute(current_id, "query Current { value }"))
        .unwrap();
    assert!(sessions
        .send(ProtocolCommand::CancelOperation {
            session_id: session_id.clone(),
            execution_id: old_id
        })
        .is_err());
    tokio::time::timeout(Duration::from_secs(3), async {
        let mut saw_response = false;
        loop {
            let event = events.recv().await.unwrap();
            assert_eq!(event.execution_id(), Some(current_id));
            match event.into_payload() {
                ProtocolEvent::ResponseReceived { body, .. } => {
                    assert_eq!(
                        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["data"]
                            ["value"],
                        "current"
                    );
                    saw_response = true;
                }
                ProtocolEvent::ExecutionFinished { outcome, .. } => {
                    assert!(saw_response);
                    assert_eq!(outcome, ExecutionOutcome::Completed);
                    break;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        sessions
            .snapshot(&session_id)
            .unwrap()
            .execution
            .unwrap()
            .state,
        NetworkExecutionState::Finished(ExecutionOutcome::Completed)
    );
    server.finish().await;
}
