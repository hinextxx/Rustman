//! Real dynamic client/server and saved-profile acceptance, no unit cases.
use rustman_network::grpc::GrpcClient;
use rustman_protocol_api::grpc::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::time::{Duration, Instant};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

async fn collect(mut call: GrpcCall) -> Result<(Vec<String>, Vec<(String, String)>, GrpcOutcome)> {
    tokio::time::timeout(Duration::from_secs(5), async {
        call.finish_sending();
        let mut messages = Vec::new();
        let mut headers = Vec::new();
        while let Some(event) = call.events.recv().await {
            match event {
                GrpcEvent::Message(v) => messages.push(v),
                GrpcEvent::Headers(v) => headers.extend(v),
            }
        }
        while call.outcome.borrow().is_none() {
            call.outcome.changed().await?;
        }
        Ok((messages, headers, call.outcome.borrow().clone().unwrap()))
    })
    .await?
}
async fn qualify() -> Result<()> {
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let schema = client.import(vec![ProtoSource { name: "manual.proto".into(), content: r#"
        syntax = "proto3"; package manual;
        message Input { string query = 1; }
        message Reply { uint64 value = 1; bytes raw = 2; }
        service Example { rpc Lookup(Input) returns (Reply); rpc Unconfigured(Input) returns (Reply); rpc Stream(Input) returns (stream Reply); }
    "#.into() }]).await?;
    let unary = GrpcCustomConfig {
        descriptors: schema.descriptors.clone(),
        method: "/manual.Example/Lookup".into(),
        response: GrpcCustomResponse::Unary { json: r#"{"value":"18446744073709551615","raw":"AP+A"}"#.into() },
        metadata: vec![("x-response".into(), "custom".into())],
    };
    let manager = SimulatorManager::default();
    manager
        .execute(SimulatorCommand::ValidateGrpcCustom {
            config: Box::new(unary.clone()),
        })
        .await?;
    assert!(
        matches!(manager.execute(SimulatorCommand::List).await?, SimulatorResult::Instances(v) if v.is_empty())
    );
    for path in ["/manual.Example/Stream", "/manual.Example/Missing", "invalid"] {
        let mut invalid = unary.clone();
        invalid.method = path.into();
        assert!(
            manager
                .execute(SimulatorCommand::ValidateGrpcCustom {
                    config: Box::new(invalid)
                })
                .await
                .is_err()
        );
    }
    let mut invalid = unary.clone();
    invalid.response = GrpcCustomResponse::Unary { json: r#"{"unknown":true}"#.into() };
    assert!(
        manager
            .execute(SimulatorCommand::ValidateGrpcCustom {
                config: Box::new(invalid)
            })
            .await
            .is_err()
    );
    let mut invalid = unary.clone();
    invalid.metadata = vec![("grpc-status".into(), "0".into())];
    assert!(
        manager
            .execute(SimulatorCommand::ValidateGrpcCustom {
                config: Box::new(invalid)
            })
            .await
            .is_err()
    );

    let root = std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("unary-service-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Grpc);
    profile.config = SimulatorConfig::Grpc(Box::new(GrpcServerConfig {
        custom: Some(Box::new(unary.clone())),
        delay_ms: 80,
        ..Default::default()
    }));
    std::fs::write(root.join("profile.json"), serde_json::to_vec(&profile)?)?;
    let profile: SimulatorProfile =
        serde_json::from_slice(&std::fs::read(root.join("profile.json"))?)?;
    profile.validate()?;
    assert!(
        matches!(manager.execute(SimulatorCommand::List).await?, SimulatorResult::Instances(v) if v.is_empty())
    );
    for status_code in [0, 7] {
        let mut profile = profile.clone();
        let SimulatorConfig::Grpc(config) = &mut profile.config else {
            unreachable!()
        };
        config.status_code = status_code;
        let SimulatorResult::Started(instance) =
            manager.execute(SimulatorCommand::Start { profile }).await?
        else {
            panic!("service start missing")
        };
        let connection = GrpcConnection {
            endpoint: instance.endpoints[0].uri.clone(),
            metadata: Vec::new(),
            timeout_ms: 2000,
            security: Default::default(),
        };
        let discovered = client.discover(connection.clone()).await?;
        assert_eq!(discovered.methods, schema.methods);
        let start = Instant::now();
        let (messages, headers, outcome) = collect(client.start(
            connection.clone(),
            schema.clone(),
            unary.method.clone(),
            r#"{"query":"ignored-by-fixed-response"}"#.into(),
        )?)
        .await?;
        assert_eq!(outcome.code, i32::try_from(status_code)?);
        assert!(start.elapsed() >= Duration::from_millis(70));
        if status_code == 0 {
            let value: serde_json::Value = serde_json::from_str(&messages[0])?;
            assert_eq!(value["value"], "18446744073709551615");
            assert_eq!(value["raw"], "AP+A");
            assert!(headers.contains(&("x-response".into(), "custom".into())));
        } else {
            assert!(messages.is_empty());
            assert!(
                outcome
                    .trailers
                    .contains(&("x-response".into(), "custom".into()))
            );
        }
        let (_, _, missing) = collect(client.start(
            connection,
            schema.clone(),
            "/manual.Example/Unconfigured".into(),
            "{}".into(),
        )?)
        .await?;
        assert_eq!(missing.code, 12);
        manager
            .execute(SimulatorCommand::Stop {
                simulator_id: instance.id,
            })
            .await?;
        let _rebound = tokio::net::TcpListener::bind(instance.bound_address).await?;
    }
    let mut delayed_profile = profile;
    let SimulatorConfig::Grpc(config) = &mut delayed_profile.config else { unreachable!() };
    config.delay_ms = 1000;
    let SimulatorResult::Started(instance) = manager.execute(SimulatorCommand::Start { profile: delayed_profile }).await? else { panic!("missing delayed service") };
    let mut observations = manager.subscribe();
    let call = client.start(GrpcConnection { endpoint: instance.endpoints[0].uri.clone(), metadata: Vec::new(), timeout_ms: 3000, security: Default::default() }, schema.clone(), unary.method.clone(), "{}".into())?;
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(observations.recv().await, Some(SimulatorEvent::Traffic { direction: TrafficDirection::ClientToServer, .. })) { break; }
        }
    }).await?;
    manager.execute(SimulatorCommand::Stop { simulator_id: instance.id }).await?;
    let (messages, _, canceled) = collect(call).await?;
    assert!(messages.is_empty() && canceled.code != 0);
    let _rebound = tokio::net::TcpListener::bind(instance.bound_address).await?;
    manager.execute(SimulatorCommand::Shutdown).await?;
    println!(
        "PASS imported unary schema, invalid response/stream/metadata rejection, exact uint64/bytes, reflection, status, delay, metadata, inactive profile reload, Stop/rebind: {}",
        root.display()
    );
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}
