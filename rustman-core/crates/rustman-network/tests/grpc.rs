#![cfg(feature = "grpc")]
use rustman_network::grpc::GrpcClient;
use rustman_protocol_api::grpc::*;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::{
    GrpcServerConfig, SimulatorCommand, SimulatorConfig, SimulatorControlPort, SimulatorKind,
    SimulatorProfile, SimulatorResult,
};
use std::time::Duration;

#[tokio::test]
async fn grpc_reflection_falls_back_to_v1alpha_only_service() {
    use prost::Message;
    let client=GrpcClient::new(tokio::runtime::Handle::current());
    let schema=client.import(vec![ProtoSource {name:"inspection.proto".into(),content:include_str!("../../rustman-simulator/proto/inspection.proto").into()}]).await.unwrap();
    let service=tonic_reflection::server::Builder::configure()
        .register_file_descriptor_set(prost_types::FileDescriptorSet::decode(schema.descriptors.as_slice()).unwrap())
        .build_v1alpha().unwrap();
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address=listener.local_addr().unwrap();
    let incoming=futures_util::stream::unfold(listener,|listener| async { Some((listener.accept().await.map(|(stream,_)|stream),listener)) });
    let stop=tokio_util::sync::CancellationToken::new();
    let stopped=stop.clone();
    let server=tokio::spawn(async move { tonic::transport::Server::builder().add_service(service).serve_with_incoming_shutdown(incoming,stopped.cancelled_owned()).await.unwrap(); });
    let discovered=client.discover(GrpcConnection {endpoint:format!("http://{address}"),metadata:vec![],timeout_ms:3000,security:Default::default()}).await.unwrap();
    assert_eq!(discovered.methods,schema.methods);
    stop.cancel(); server.await.unwrap();
}

#[tokio::test]
#[ignore = "requires RUSTMAN_GRPCURL pointing to an independent test-only grpcurl binary"]
async fn grpcurl_interoperates_with_rustman_plaintext_streams_and_mtls_fixture() {
    let binary=std::env::var("RUSTMAN_GRPCURL").expect("RUSTMAN_GRPCURL");
    let (manager,config)=fixture(Default::default()).await;
    let address=config.endpoint.trim_start_matches("http://").to_string();
    let command=|binary:String, args:Vec<String>, input:&str| {
        use std::io::Write;
        let mut child=std::process::Command::new(binary).args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let output=child.wait_with_output().unwrap();
        assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
        serde_json::Deserializer::from_slice(&output.stdout).into_iter::<serde_json::Value>().collect::<Result<Vec<_>,_>>().unwrap()
    };
    for (method,count,input) in [("Echo",1,"{\"text\":\"independent\"}"),("Watch",3,"{\"text\":\"independent\"}"),("Collect",1,"{\"text\":\"first\"}\n{\"text\":\"second\"}"),("Chat",2,"{\"text\":\"first\"}\n{\"text\":\"second\"}")] {
        let args=vec!["-plaintext".into(),"-max-time".into(),"5".into(),"-d".into(),"@".into(),address.clone(),format!("rustman.inspection.Inspection/{method}")];
        let binary=binary.clone();
        let values=tokio::task::spawn_blocking(move||command(binary,args,input)).await.unwrap();
        assert_eq!(values.len(),count);
        assert!(values[0].get("text").is_some());
    }
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
    let file=|name:&str|format!("{}/tests/fixtures/tls/{name}",env!("CARGO_MANIFEST_DIR"));
    let (manager,config)=fixture(GrpcServerConfig {tls:Some(rustman_simulator_api::HttpServerTlsFiles {certificate_file:file("server.pem"),private_key_file:file("server-key.pem"),client_ca_file:Some(file("ca.pem"))}),..Default::default()}).await;
    let args=vec!["-cacert".into(),file("ca.pem"),"-cert".into(),file("client.pem"),"-key".into(),file("client-key.pem"),"-max-time".into(),"5".into(),"-d".into(),"@".into(),config.endpoint.trim_start_matches("https://").into(),"rustman.inspection.Inspection/Echo".into()];
    let values=tokio::task::spawn_blocking(move||command(binary,args,"{\"text\":\"secure\"}")).await.unwrap();
    assert_eq!(values[0]["text"],"secure");
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}

#[tokio::test]
async fn grpc_authoring_inspects_nested_fields_and_generates_valid_bounded_templates() {
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let schema = client.import(vec![ProtoSource { name: "authoring.proto".into(), content: r#"
        syntax = "proto3";
        package authoring;
        enum Mode { IDLE = 0; ACTIVE = 1; }
        message Child { int64 count = 1; bytes raw = 2; }
        message Input {
            string first_name = 1; Child child = 2; repeated Child children = 3;
            map<string, Child> lookup = 4; Mode mode = 5; Input recursive = 6;
            oneof choice { string a = 7; int32 b = 8; }
        }
        service Service { rpc Echo(Input) returns (Child); }
    "#.into() }]).await.unwrap();
    let path = "/authoring.Service/Echo";
    let details = client.describe(&schema, path).unwrap();
    assert!(details.truncated);
    assert!(details.fields.iter().any(|f| f.path == "child.count" && !f.response));
    assert!(details.fields.iter().any(|f| f.response && f.path == "count"));
    assert!(details.fields.iter().any(|f| f.field_type.contains("ACTIVE")));
    assert!(details.fields.iter().any(|f| f.cardinality == "map"));
    let text = client.template(&schema, path).unwrap();
    client.validate_message(&schema, path, &text).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["firstName"], "");
    assert_eq!(value["child"]["count"], "0");
    assert_eq!(value["children"], serde_json::json!([]));
    assert!(value.get("a").is_none() && value.get("b").is_none());
    let error = client.validate_message(&schema, path, "{\n\"child\":\"private-secret\"}").unwrap_err().user_message();
    assert!(error.contains("line 2") && error.contains("Schema"));
    assert!(!error.contains("private-secret"));
    let fields = (1..=300).map(|n| format!("string field_{n} = {n};")).collect::<String>();
    let wide = client.import(vec![ProtoSource { name: "wide.proto".into(), content: format!("syntax = \"proto3\"; message Wide {{ {fields} }} service S {{ rpc Call(Wide) returns(Wide); }}") }]).await.unwrap();
    let details = client.describe(&wide, "/S/Call").unwrap();
    assert_eq!(details.fields.len(), 256);
    assert!(details.truncated);
    assert!(client.template(&wide, "/S/Call").is_err());
}

async fn fixture(config: GrpcServerConfig) -> (SimulatorManager, GrpcConnection) {
    let manager = SimulatorManager::default();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Grpc);
    profile.config = SimulatorConfig::Grpc(Box::new(config));
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .unwrap()
    else {
        panic!("start")
    };
    (
        manager,
        GrpcConnection {
            endpoint: instance.endpoints[0].uri.clone(),
            metadata: vec![],
            timeout_ms: 3000,
            security: Default::default(),
        },
    )
}
async fn result(call: &mut GrpcCall) -> (Vec<String>, GrpcOutcome) {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut messages = Vec::new();
        while let Some(event) = call.events.recv().await {
            if let GrpcEvent::Message(message) = event {
                messages.push(message);
            }
        }
        while call.outcome.borrow().is_none() {
            call.outcome.changed().await.unwrap();
        }
        (messages, call.outcome.borrow().clone().unwrap())
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn grpc_dynamic_discovery_unary_and_all_stream_shapes() {
    let (manager, config) = fixture(Default::default()).await;
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let schema = client.discover(config.clone()).await.unwrap();
    assert_eq!(schema.methods.len(), 4);
    for (name, count) in [("Echo", 1), ("Watch", 3), ("Collect", 1), ("Chat", 2)] {
        let path = format!("/rustman.inspection.Inspection/{name}");
        let mut call = client
            .start(
                config.clone(),
                schema.clone(),
                path,
                r#"{"text":"hello"}"#.into(),
            )
            .unwrap();
        if let Some(input) = &call.input {
            input.send(r#"{"text":" world"}"#.into()).await.unwrap();
        }
        call.finish_sending();
        let (messages, outcome) = result(&mut call).await;
        assert_eq!(outcome.code, 0, "{}: {}", name, outcome.message);
        assert_eq!(messages.len(), count);
        assert!(messages[0].contains("hello"));
        if name == "Collect" {
            assert!(messages[0].contains("hello world"));
        }
    }
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}
#[tokio::test]
async fn grpc_deadline_cancel_errors_and_invalid_input_are_explicit() {
    let (manager, config) = fixture(GrpcServerConfig {
        delay_ms: 700,
        ..Default::default()
    })
    .await;
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let schema = client.discover(config.clone()).await.unwrap();
    let path = "/rustman.inspection.Inspection/Echo".to_string();
    for json in [r#"{"unknown":true}"#, "{} trailing", r#"{"sequence":-1}"#] {
        assert!(client
            .start(config.clone(), schema.clone(), path.clone(), json.into())
            .is_err());
    }
    let mut short = config.clone();
    short.timeout_ms = 100;
    let mut call = client
        .start(short, schema.clone(), path.clone(), "{}".into())
        .unwrap();
    assert_eq!(result(&mut call).await.1.code, 4);
    let mut call = client.start(config, schema, path, "{}".into()).unwrap();
    call.cancel();
    assert_eq!(result(&mut call).await.1.code, 1);
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
    let (manager, config) = fixture(GrpcServerConfig {
        status_code: 7,
        ..Default::default()
    })
    .await;
    let schema = client.discover(config.clone()).await.unwrap();
    let mut call = client
        .start(
            config,
            schema,
            "/rustman.inspection.Inspection/Echo".into(),
            "{}".into(),
        )
        .unwrap();
    let outcome = result(&mut call).await.1;
    assert_eq!(outcome.code, 7);
    assert!(outcome
        .trailers
        .contains(&("x-rustman-error".into(), "configured".into())));
    assert!(outcome
        .trailers
        .contains(&("fixture-bin".into(), "AP8=".into())));
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}
#[tokio::test]
async fn grpc_memory_import_has_no_filesystem_fallback_and_enforces_bounds() {
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let schema = client
        .import(vec![ProtoSource {
            name: "inspection.proto".into(),
            content: include_str!("../../rustman-simulator/proto/inspection.proto").into(),
        }])
        .await
        .unwrap();
    assert_eq!(schema.methods.len(), 4);
    assert!(client
        .import(vec![ProtoSource {
            name: "escape.proto".into(),
            content: "syntax=\"proto3\"; import \"../../secret.proto\";".into()
        }])
        .await
        .is_err());
    assert!(client
        .import(vec![ProtoSource {
            name: "../escape.proto".into(),
            content: String::new()
        }])
        .await
        .is_err());
    assert!(client.inspect(&vec![0; MAX_GRPC_SCHEMA_BYTES + 1]).is_err());
    assert!(client
        .validate_message(
            &schema,
            &schema.methods[0].path,
            &" ".repeat(MAX_GRPC_MESSAGE_BYTES + 1)
        )
        .is_err());
}

fn tls_file(name: &str) -> String {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tls")
        .join(name)
        .to_string_lossy()
        .into_owned()
}
fn tls_material(origin: &str) -> rustman_protocol_api::TlsClientConfig {
    rustman_protocol_api::TlsClientConfig {
        origin: origin.into(),
        ca_pem: Some(std::fs::read(tls_file("ca.pem")).unwrap()),
        client_certificate_pem: Some(std::fs::read(tls_file("client.pem")).unwrap()),
        client_key_pem: Some(std::fs::read(tls_file("client-key.pem")).unwrap().into()),
    }
}
#[tokio::test]
async fn grpc_mtls_and_authorization_protect_reflection_and_all_call_shapes() {
    let (manager, mut config) = fixture(GrpcServerConfig {
        tls: Some(rustman_simulator_api::HttpServerTlsFiles {
            certificate_file: tls_file("server.pem"),
            private_key_file: tls_file("server-key.pem"),
            client_ca_file: Some(tls_file("ca.pem")),
        }),
        required_authorization: "Bearer fixture-only".into(),
        ..Default::default()
    })
    .await;
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    assert!(client.discover(config.clone()).await.is_err());
    config.security.tls = Some(tls_material(&config.endpoint));
    assert!(client.discover(config.clone()).await.is_err());
    config.metadata = vec![("authorization".into(), "Bearer fixture-only".into())];
    let schema = client.discover(config.clone()).await.unwrap();
    let mut no_identity = config.clone();
    let tls = no_identity.security.tls.as_mut().unwrap();
    tls.client_certificate_pem = None;
    tls.client_key_pem = None;
    assert!(client.discover(no_identity).await.is_err());
    let mut wrong_origin = config.clone();
    wrong_origin.security.tls.as_mut().unwrap().origin = "https://example.test".into();
    assert!(client.discover(wrong_origin).await.is_err());
    for name in ["Echo", "Watch", "Collect", "Chat"] {
        let path = format!("/rustman.inspection.Inspection/{name}");
        let mut denied = config.clone();
        denied.metadata.clear();
        let mut call = client
            .start(denied, schema.clone(), path.clone(), "{}".into())
            .unwrap();
        call.finish_sending();
        assert_eq!(result(&mut call).await.1.code, 16);
        let mut call = client
            .start(
                config.clone(),
                schema.clone(),
                path,
                r#"{"text":"secure"}"#.into(),
            )
            .unwrap();
        call.finish_sending();
        let (messages, outcome) = result(&mut call).await;
        assert_eq!(outcome.code, 0, "{name}: {}", outcome.message);
        assert!(messages[0].contains("secure"));
    }
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}
#[tokio::test]
async fn grpc_idle_stream_revocation_and_expiry_fail_closed() {
    use rustman_protocol_api::{HttpCredentialGuard, HttpSecurityConfig};
    use tokio_util::sync::CancellationToken;
    let (manager, config) = fixture(Default::default()).await;
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let schema = client.discover(config.clone()).await.unwrap();
    for expired in [false, true] {
        let invalidation = CancellationToken::new();
        let mut secured = config.clone();
        secured.security = HttpSecurityConfig {
            session_auth: true,
            credential_guard: Some(HttpCredentialGuard::with_lifetime(
                || true,
                invalidation.clone(),
                expired.then(|| std::time::Instant::now() + Duration::from_millis(150)),
            )),
            ..Default::default()
        };
        let mut call = client
            .start(
                secured.clone(),
                schema.clone(),
                "/rustman.inspection.Inspection/Collect".into(),
                "{}".into(),
            )
            .unwrap();
        if !expired {
            invalidation.cancel();
        }
        assert_eq!(result(&mut call).await.1.code, 16);
        assert!(client.discover(secured).await.is_err());
    }
    let mut missing = config;
    missing.security.session_auth = true;
    assert!(client.discover(missing).await.is_err());
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}
#[tokio::test]
async fn grpc_slow_consumer_cancellation_and_admission_are_bounded() {
    let (manager, config) = fixture(GrpcServerConfig {
        stream_count: 100,
        interval_ms: 10,
        ..Default::default()
    })
    .await;
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let schema = client.discover(config.clone()).await.unwrap();
    let path = "/rustman.inspection.Inspection/Watch".to_string();
    let mut calls = (0..8)
        .map(|_| {
            client
                .start(config.clone(), schema.clone(), path.clone(), "{}".into())
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        client.start(config.clone(), schema.clone(), path.clone(), "{}".into()),
        Err(rustman_protocol_api::ProtocolError::RuntimeBusy)
    ));
    tokio::time::sleep(Duration::from_millis(250)).await;
    for call in &mut calls {
        assert!(call.events.len() <= GRPC_QUEUE_CAPACITY);
        call.cancel();
        tokio::time::timeout(Duration::from_secs(1), async {
            while call.outcome.borrow().is_none() {
                call.outcome.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
        assert_eq!(call.outcome.borrow().as_ref().unwrap().code, 1);
    }
    drop(calls);
    let mut call = client.start(config, schema, path, "{}".into()).unwrap();
    call.cancel();
    assert_eq!(result(&mut call).await.1.code, 1);
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}
#[tokio::test]
async fn grpc_metadata_validation_and_proxy_policy_are_explicit() {
    let (manager, mut config) = fixture(Default::default()).await;
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    for key in ["X-UPPER", "grpc-timeout", "host"] {
        config.metadata = vec![(key.into(), "test".into())];
        assert!(client.discover(config.clone()).await.is_err());
    }
    config.metadata = vec![("data-bin".into(), "not base64!".into())];
    assert!(client.discover(config.clone()).await.is_err());
    config.metadata = vec![("data-bin".into(), "AP8=".into())];
    assert_eq!(
        client.discover(config.clone()).await.unwrap().methods.len(),
        4
    );
    config.security.http_proxy = Some("http://127.0.0.1:1".into());
    assert!(client
        .discover(config)
        .await
        .unwrap_err()
        .user_message()
        .contains("proxies"));
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}

#[tokio::test]
async fn grpc_shutdown_drains_open_streams_and_closes_admission() {
    let (manager, config) = fixture(Default::default()).await;
    let client = GrpcClient::new(tokio::runtime::Handle::current());
    let schema = client.discover(config.clone()).await.unwrap();
    let mut call = client.start(config.clone(), schema.clone(), "/rustman.inspection.Inspection/Collect".into(), "{}".into()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), client.shutdown()).await.unwrap().unwrap();
    assert_eq!(result(&mut call).await.1.code, 1);
    assert!(client.start(config.clone(), schema, "/rustman.inspection.Inspection/Collect".into(), "{}".into()).is_err());
    assert!(client.discover(config).await.is_err());
    assert!(client.import(vec![]).await.is_err());
    client.shutdown().await.unwrap();
    manager.execute(SimulatorCommand::Shutdown).await.unwrap();
}
