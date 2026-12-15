//! Finite real client/service outcome qualification, not a unit suite or external peer claim.
use rustman_application::sessions::{network_sessions, NetworkSessionEvents};
use rustman_network::GraphqlAdapter;
use rustman_protocol_api::*;
use rustman_protocol_runtime::{spawn_protocol_runtime, AdapterRegistration};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf, time::Duration};
#[path = "support/http_peer.rs"]
mod http_peer;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

async fn next(events: &mut NetworkSessionEvents) -> Result<ProtocolEvent> {
    tokio::time::timeout(Duration::from_secs(5), events.recv()).await?
        .ok_or_else(|| "Protocol event stream ended".into())
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("graphql-outcomes-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let manager = SimulatorManager::default();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Graphql);
    profile.config = SimulatorConfig::Graphql(GraphqlServerConfig {
        default_name: "Configured peer".into(), error_message: "Configured nullable error".into(),
        tick_message: "Configured tick".into(), initial_counter: 41, ..Default::default()
    });
    std::fs::write(root.join("profile.json"), serde_json::to_vec(&profile)?)?;
    let profile: SimulatorProfile = serde_json::from_slice(&std::fs::read(root.join("profile.json"))?)?;
    assert!(matches!(manager.execute(SimulatorCommand::List).await?, SimulatorResult::Instances(instances) if instances.is_empty()));
    let SimulatorResult::Started(instance) = manager.execute(SimulatorCommand::Start {
        profile,
    }).await? else { return Err("Missing GraphQL service".into()); };
    let address = instance.bound_address;
    let mut http = http_peer::Peer::new().await?;
    let (status, body) = http.request(HttpMethod::Post, format!("http://{address}/graphql"),
        vec![("Content-Type".into(), "application/json".into())],
        serde_json::json!({"query":"{ hello counter error }"}).to_string().into_bytes()).await?;
    assert_eq!(status, 200);
    let response: serde_json::Value = serde_json::from_slice(&body)?;
    assert_eq!(response["data"]["hello"], "Hello, Configured peer!");
    assert_eq!(response["data"]["counter"], 41);
    assert!(response["data"]["error"].is_null());
    assert_eq!(response["errors"][0]["message"], "Configured nullable error");
    let (status, _) = http.get(format!("http://{address}/not-a-graphql-route"), vec![]).await?;
    assert_eq!(status, 404);
    http.close().await?;
    let (runtime, source) = spawn_protocol_runtime(vec![AdapterRegistration::of::<GraphqlAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, source);
    let session = SessionId::new("graphql-outcome-qualification")?;
    let result = async {
        sessions.send(ProtocolCommand::Connect {
            session_id: session.clone(),
            config: ProtocolConfig::Graphql(GraphqlConnectionConfig {
                url: format!("http://{address}/graphql"), headers: vec![],
                operation_timeout_ms: 3000, security: Default::default(), connection_init: None,
            }),
        })?;
        loop {
            match next(&mut events).await?.into_payload() {
                ProtocolEvent::SchemaReceived { .. } => break,
                ProtocolEvent::Error { message, .. } => return Err(message.into()),
                _ => {}
            }
        }
        for (query, expected_count, cancel) in [
            ("subscription Check { ticks }", 1, false),
            ("subscription Check { ticks(count: 3, intervalMs: 10) { sequence message } }", 3, false),
            ("subscription Check { ticks(count: 30, intervalMs: 1000) { sequence message } }", 1, true),
        ] {
            let execution = ExecutionId::new();
            sessions.send(ProtocolCommand::Execute {
                session_id: session.clone(), execution_id: execution,
                operation: ProtocolOperation::GraphqlSubscription {
                    query: query.into(), variables: serde_json::json!({}),
                    operation_name: Some("Check".into()), headers: vec![], connection: None,
                },
            })?;
            let mut messages = Vec::new();
            let mut completion_notice = false;
            let outcome = loop {
                let event = next(&mut events).await?;
                if event.execution_id() != Some(execution) { continue; }
                match event.into_payload() {
                    ProtocolEvent::MessageReceived { payload, .. } => {
                        messages.push(serde_json::from_slice::<serde_json::Value>(&payload)?);
                        if cancel && messages.len() == 1 {
                            sessions.send(ProtocolCommand::CancelOperation {
                                session_id: session.clone(), execution_id: execution,
                            })?;
                        }
                    }
                    ProtocolEvent::OperationCompleted { .. } => completion_notice = true,
                    ProtocolEvent::ExecutionFinished { outcome, .. } => break outcome,
                    _ => {}
                }
            };
            assert_eq!(messages.len(), expected_count);
            if cancel {
                assert_eq!(outcome, ExecutionOutcome::Canceled);
                assert!(!completion_notice);
            } else if expected_count == 1 {
                assert!(messages[0]["errors"].as_array().is_some_and(|errors| !errors.is_empty()));
                assert!(matches!(outcome, ExecutionOutcome::Failed(ref message) if message.contains("Received GraphQL errors")));
                assert!(!completion_notice, "An error envelope must not generate a success notice");
            } else {
                assert_eq!(outcome, ExecutionOutcome::Completed);
                assert!(completion_notice);
                assert_eq!(messages[2]["data"]["ticks"]["sequence"], 3);
                assert_eq!(messages[2]["data"]["ticks"]["message"], "Configured tick 3");
            }
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    }.await;
    sessions.shutdown().await?;
    manager.execute(SimulatorCommand::Shutdown).await?;
    drop(tokio::net::TcpListener::bind(address).await?);
    result?;
    std::fs::write(root.join("receipt.json"), serde_json::to_vec_pretty(&serde_json::json!({
        "result": "passed", "error_envelope_failed": true, "explicit_retry_completed": true,
        "cancel_after_first_message": true, "listener_rebound": address,
        "scope": "Rustman client/service internal loopback; no external-peer qualification"
    }))?)?;
    println!("PASS: error envelope, retry, cancellation and owner cleanup; {}", root.display());
    Ok(())
}
