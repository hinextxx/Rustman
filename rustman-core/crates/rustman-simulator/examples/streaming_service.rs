//! Independent dynamic client/service acceptance; no unit cases or GUI shortcuts.
use rustman_network::grpc::GrpcClient;
use rustman_protocol_api::grpc::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use rustman_application::simulators::grpc_authoring::{prepare, ResponseInput};
use std::time::Duration;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

async fn drain(call: &mut GrpcCall) -> Result<(Vec<String>, GrpcOutcome)> {
    let mut messages = Vec::new();
    while let Some(event) = call.events.recv().await {
        if let GrpcEvent::Message(message) = event { messages.push(message); }
    }
    while call.outcome.borrow().is_none() { call.outcome.changed().await?; }
    Ok((messages, call.outcome.borrow().clone().ok_or("Missing outcome")?))
}
async fn first(call: &mut GrpcCall) -> Result<()> {
    loop {
        if let Some(GrpcEvent::Message(_)) = call.events.recv().await { return Ok(()); }
        if call.outcome.borrow().is_some() { return Err("Stream ended before first message".into()); }
    }
}
async fn qualify() -> Result<()> {
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let proto = r#"syntax = "proto3"; package authored;
        enum Mode { OFF = 0; ON = 1; }
        message Input { Mode mode = 1; oneof choice { string name = 2; uint32 id = 3; } }
        message Reply { uint64 sequence = 1; bytes raw = 2; }
        service Example { rpc Watch(Input) returns (stream Reply); rpc Upload(stream Input) returns (Reply); }
    "#;
    let schema = client.import(vec![ProtoSource { name: "stream.proto".into(), content: proto.into() }]).await?;
    let inspected = client.inspect(&schema.descriptors)?;
    assert_eq!(inspected.methods, schema.methods);
    assert!(client.inspect(&[1, 2, 3]).is_err());
    let authored = prepare(&inspected, ResponseInput {
        method: "/authored.Example/Watch", response: r#"[{"sequence":"9007199254740993","raw":"AP+A"}]"#,
        interval_ms: "40", terminal_status: 7, metadata: r#"[["x-response","reviewed"]]"#,
    })?;
    let GrpcCustomResponse::ServerStream { messages, terminal_status, .. } = &authored.response else { unreachable!() };
    assert_eq!(*terminal_status, 7);
    assert_eq!(messages, &[r#"{"sequence":"9007199254740993","raw":"AP+A"}"#]);
    assert!(prepare(&inspected, ResponseInput { method: "/authored.Example/Upload", response: "{}", interval_ms: "40", terminal_status: 0, metadata: "[]" }).is_err());
    let details = client.describe(&schema, "/authored.Example/Watch")?;
    assert!(details.fields.iter().any(|f| f.field_type.contains("[OFF, ON]")));
    assert_eq!(details.fields.iter().filter(|f| f.cardinality == "oneof choice").count(), 2);
    client.validate_message(&schema, "/authored.Example/Watch", r#"{"mode":"ON","name":"selected"}"#)?;
    assert!(client.validate_message(&schema, "/authored.Example/Watch", r#"{"name":"both","id":1}"#).is_err());
    let custom = GrpcCustomConfig {
        descriptors: schema.descriptors.clone(), method: "/authored.Example/Watch".into(),
        response: GrpcCustomResponse::ServerStream {
            messages: (1..=3).map(|n| format!("{{\"sequence\":\"{n}\",\"raw\":\"AP+A\"}}")).collect(),
            interval_ms: 40, terminal_status: 0,
        },
        metadata: vec![("x-response".into(), "finite-stream".into())],
    };
    let manager = SimulatorManager::default();
    manager.execute(SimulatorCommand::ValidateGrpcCustom { config: Box::new(authored) }).await?;
    manager.execute(SimulatorCommand::ValidateGrpcCustom { config: Box::new(custom.clone()) }).await?;
    for response in [
        GrpcCustomResponse::ServerStream { messages: vec![], interval_ms: 40, terminal_status: 0 },
        GrpcCustomResponse::ServerStream { messages: vec!["{}".into(); 33], interval_ms: 40, terminal_status: 0 },
        GrpcCustomResponse::ServerStream { messages: vec!["{}".into(); 32], interval_ms: 10_000, terminal_status: 0 },
    ] {
        let mut invalid = custom.clone(); invalid.response = response;
        assert!(manager.execute(SimulatorCommand::ValidateGrpcCustom { config: Box::new(invalid) }).await.is_err());
    }
    let mut invalid = custom.clone(); invalid.method = "/authored.Example/Upload".into();
    assert!(manager.execute(SimulatorCommand::ValidateGrpcCustom { config: Box::new(invalid) }).await.is_err());
    let mut invalid = custom.clone(); invalid.response = GrpcCustomResponse::ServerStream { messages: vec!["{\"unknown\":1}".into()], interval_ms: 10, terminal_status: 0 };
    assert!(manager.execute(SimulatorCommand::ValidateGrpcCustom { config: Box::new(invalid) }).await.unwrap_err().user_message().contains("Stream message 1"));
    let root = std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("streaming-service-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("stream.proto"), proto)?;
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Grpc);
    profile.config = SimulatorConfig::Grpc(Box::new(GrpcServerConfig { custom: Some(Box::new(custom)), ..Default::default() }));
    std::fs::write(root.join("profile.json"), serde_json::to_vec(&profile)?)?;
    let profile: SimulatorProfile = serde_json::from_slice(&std::fs::read(root.join("profile.json"))?)?;
    assert!(matches!(manager.execute(SimulatorCommand::List).await?, SimulatorResult::Instances(v) if v.is_empty()));
    for terminal in [0, 7] {
        let mut profile = profile.clone();
        let SimulatorConfig::Grpc(config) = &mut profile.config else { unreachable!() };
        let GrpcCustomResponse::ServerStream { terminal_status, .. } = &mut config.custom.as_mut().unwrap().response else { unreachable!() };
        *terminal_status = terminal;
        let SimulatorResult::Started(instance) = manager.execute(SimulatorCommand::Start { profile }).await? else { return Err("Missing start".into()); };
        let connection = GrpcConnection { endpoint: instance.endpoints[0].uri.clone(), metadata: vec![], timeout_ms: 3000, security: Default::default() };
        assert_eq!(client.discover(connection.clone()).await?.methods, schema.methods);
        let mut call = client.start(connection.clone(), schema.clone(), "/authored.Example/Watch".into(), "{}".into())?;
        call.finish_sending();
        let (messages, outcome) = drain(&mut call).await?;
        let sequences = messages.iter().map(|m| serde_json::from_str::<serde_json::Value>(m).unwrap()["sequence"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(sequences, vec!["1", "2", "3"]);
        assert_eq!(outcome.code, terminal as i32);
        if terminal != 0 { assert!(outcome.trailers.contains(&("x-response".into(), "finite-stream".into()))); }
        let mut call = client.start(connection.clone(), schema.clone(), "/authored.Example/Watch".into(), "{}".into())?;
        first(&mut call).await?; call.cancel();
        let (_, canceled) = drain(&mut call).await?; assert_ne!(canceled.code, 0);
        let mut call = client.start(connection, schema.clone(), "/authored.Example/Watch".into(), "{}".into())?;
        first(&mut call).await?;
        manager.execute(SimulatorCommand::Stop { simulator_id: instance.id }).await?;
        let (_, stopped) = drain(&mut call).await?; assert_ne!(stopped.code, 0);
        let _rebound = tokio::net::TcpListener::bind(instance.bound_address).await?;
    }
    let mut limited = profile.clone();
    let SimulatorConfig::Grpc(config) = &mut limited.config else { unreachable!() };
    config.custom.as_mut().unwrap().response = GrpcCustomResponse::ServerStream {
        messages: vec!["{}".into(); 32], interval_ms: 200, terminal_status: 0,
    };
    let SimulatorResult::Started(instance) = manager.execute(SimulatorCommand::Start { profile: limited }).await? else { return Err("Missing limited start".into()); };
    let connection = GrpcConnection { endpoint: instance.endpoints[0].uri.clone(), metadata: vec![], timeout_ms: 20_000, security: Default::default() };
    let mut calls = Vec::new();
    let mut peers = Vec::new();
    for _ in 0..32 {
        // Each client has its own eight-call admission budget. Independent peers
        // are necessary to qualify the service's separate 32-call limit.
        let peer = GrpcClient::new(tokio::runtime::Handle::current());
        let mut call = peer.start(connection.clone(), schema.clone(), "/authored.Example/Watch".into(), "{}".into())?;
        assert!(matches!(call.events.recv().await, Some(GrpcEvent::Headers(_))));
        peers.push(peer);
        calls.push(call);
    }
    let mut rejected = client.start(connection, schema.clone(), "/authored.Example/Watch".into(), "{}".into())?;
    assert_eq!(drain(&mut rejected).await?.1.code, 8);
    for call in &calls { call.cancel(); }
    drop(calls);
    for peer in peers { peer.shutdown().await?; }
    manager.execute(SimulatorCommand::Stop { simulator_id: instance.id }).await?;
    let _rebound = tokio::net::TcpListener::bind(instance.bound_address).await?;
    manager.execute(SimulatorCommand::Shutdown).await?;
    std::fs::write(root.join("result.txt"), "PASS: descriptor guidance, bounds, typed finite order, terminal status, reflection, peer cancellation, 32-call admission, Stop, rebind and inactive saved-profile reload\n")?;
    println!("PASS: finite custom streaming {}", root.display());
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}
