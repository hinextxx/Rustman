//! Independent Tungstenite server, shared desktop host, and real headless process.
use super::*;
use futures_util::{SinkExt, StreamExt};
use rustman_application::{
    domain::request::{WebSocketDefinition, WebSocketPayload},
    exchange::ConflictPolicy,
    runner::{fixtures::run_with_fixtures, RunProtocol, StepStatus},
};
use tokio_tungstenite::tungstenite::Message;

fn workflow(url: &str, payload: WebSocketPayload, timeout: u64) -> serde_json::Value {
    let definition = RequestDefinition::new(
        "WebSocket echo",
        ProtocolDefinition::Websocket(WebSocketDefinition {
            url: url.into(),
            payload,
            ..Default::default()
        }),
    );
    serde_json::json!({"format":"rustman-workflow","version":2,"data":{
        "format":"rustman-collections","version":1,"credentials_included":false,
        "collections":[{"id":0,"parent":null,"name":"WebSocket scenarios"}],
        "requests":[{"collection":0,"definition":definition}],"environments":[]
    },"profiles":[{"name":"Echo smoke","collection":0,"requests":[0],"environment":null,
        "options":{"iterations":1,"delay_ms":0,"timeout_ms":timeout,"stop_on_failure":true},
        "rules":[{"request":0,"rules":{"assertions":[{"kind":"websocket_echo"}],"extractors":[]}}],"fixtures":[]}]})
}

async fn desktop_run(bundle: &str, token: CancellationToken) -> RunReport {
    let worker =
        PathBuf::from(std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("storage worker"));
    let dir = tempfile::tempdir().unwrap();
    let owner = TursoStorageClient::connect(
        &worker,
        &dir.path().join("state.db"),
        StorageLimits::default(),
    )
    .await
    .unwrap();
    let ws = DesktopWorkspace::create(Arc::new(owner.clone()), "WS scenario".into())
        .await
        .unwrap();
    let grpc = rustman_runner_host::grpc_service();
    let (import, ids) = ws
        .preview_workflow_import(bundle, ConflictPolicy::Reject, Some(&grpc))
        .await
        .unwrap();
    ws.import_collections(import).await.unwrap();
    let plan = ws.capture_profile(ids[0], Some(&grpc)).await.unwrap();
    let executor = rustman_runner_host::executor(
        grpc,
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::for_host(Path::new(CLI))),
        Default::default(),
    );
    let services = rustman_runner_host::local_fixtures();
    let unrelated = services
        .start(SimulatorProfile::loopback(SimulatorKind::WebSocket))
        .await
        .unwrap();
    let echo = unrelated
        .endpoints
        .iter()
        .find(|endpoint| endpoint.name == "Echo")
        .expect("interactive WebSocket echo endpoint");
    let (mut interactive, _) = tokio_tungstenite::client_async(
        echo.uri.as_str(),
        tokio::net::TcpStream::connect(unrelated.bound_address)
            .await
            .unwrap(),
    )
    .await
    .unwrap();
    let id = ExecutionId::new();
    let (tx, _) = tokio::sync::watch::channel(RunProgress {
        id,
        completed: 0,
        total: plan.total(),
        active: None,
    });
    let report = run_with_fixtures(
        plan,
        id,
        0,
        &executor,
        &Default::default(),
        token,
        tx,
        services.clone(),
    )
    .await
    .unwrap();
    assert_eq!(services.list().await.unwrap().len(), 1);
    interactive
        .send(Message::Text("interactive-still-open".into()))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let frame = interactive.next().await.unwrap().unwrap();
            if matches!(frame, Message::Text(ref text) if text.as_str() == "interactive-still-open")
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    interactive.close(None).await.unwrap();
    services.stop(unrelated.id).await.unwrap();
    owner.close().await;
    report
}

#[tokio::test]
#[ignore = "requires RUSTMAN_STORAGED_TEST_BIN; independent real WebSocket server"]
async fn websocket_scenarios_bound_echo_close_timeout_stop_and_traffic() {
    for mode in [
        "text",
        "binary",
        "unmatched",
        "close",
        "timeout",
        "stop",
        "bytes",
        "events",
        "handshake",
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let token = CancellationToken::new();
        let stop = token.clone();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            if mode == "handshake" {
                stream
                    .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
                    .await
                    .unwrap();
                return;
            }
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let frame = socket.next().await.unwrap().unwrap();
            match mode {
                "text" | "binary" => socket.send(frame).await.unwrap(),
                "unmatched" => {
                    socket
                        .send(Message::Text("unrelated".into()))
                        .await
                        .unwrap();
                    socket.send(frame).await.unwrap();
                }
                "close" => socket.close(None).await.unwrap(),
                "stop" => stop.cancel(),
                "bytes" => {
                    for _ in 0..3 {
                        if socket
                            .send(Message::Binary(vec![1; 512 * 1024].into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                "events" => {
                    for _ in 0..300 {
                        if socket
                            .send(Message::Text("different".into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                _ => {}
            }
            // A terminal Runner result must be followed by actual peer closure, not a lost handle.
            tokio::time::timeout(Duration::from_secs(7), async {
                while let Some(Ok(frame)) = socket.next().await {
                    if frame.is_close() {
                        break;
                    }
                }
            })
            .await
            .expect("scenario connection leaked");
        });
        let payload = if mode == "binary" {
            WebSocketPayload::Binary {
                bytes: vec![0, 255, 128],
            }
        } else {
            WebSocketPayload::Text {
                content: "private-echo".into(),
            }
        };
        let bundle = workflow(
            &format!("ws://{addr}"),
            payload,
            if mode == "timeout" { 150 } else { 5000 },
        );
        let result = desktop_run(&bundle.to_string(), token).await;
        let expected = match mode {
            "text" | "binary" | "unmatched" => StepStatus::Passed,
            "timeout" => StepStatus::TimedOut,
            "stop" => StepStatus::Canceled,
            _ => StepStatus::Failed,
        };
        assert_eq!(
            result.results[0].status, expected,
            "{mode}: {}",
            result.results[0].detail
        );
        assert_eq!(result.results[0].protocol, RunProtocol::WebSocket);
        assert!(!serde_json::to_string(&result)
            .unwrap()
            .contains("private-echo"));
        server.await.unwrap();
        tokio::net::TcpListener::bind(addr).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires RUSTMAN_STORAGED_TEST_BIN; real disposable WebSocket fixture"]
async fn websocket_portable_fixture_matches_desktop_and_cli() {
    let mut bundle = workflow(
        "{{WEBSOCKET_URL}}",
        WebSocketPayload::Text {
            content: r#"{"echo":true}"#.into(),
        },
        5000,
    );
    bundle["profiles"][0]["fixtures"] =
        serde_json::json!([{"kind":"websocket","variable":"WEBSOCKET_URL"}]);
    let text = serde_json::to_string_pretty(&bundle).unwrap();
    let native = desktop_run(&text, CancellationToken::new()).await;
    assert_eq!(native.status, RunStatus::Completed);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workflow.json");
    std::fs::write(&path, &text).unwrap();
    if let Some(path) = std::env::var_os("RUSTMAN_WEBSOCKET_WORKFLOW_EVIDENCE") {
        std::fs::write(path, &text).unwrap();
    }
    let mut cmd = tokio::process::Command::new(CLI);
    cmd.arg("--storage-worker")
        .arg(std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").unwrap())
        .arg("run-bundle")
        .arg("--input")
        .arg(path)
        .kill_on_drop(true);
    let cli = report(&invoke(cmd, None).await, 0);
    assert_eq!(cli.results[0].status, native.results[0].status);
    assert_eq!(cli.results[0].protocol, native.results[0].protocol);
    assert_eq!(cli.results[0].rules, native.results[0].rules);
}

#[tokio::test]
#[ignore = "requires RUSTMAN_STORAGED_TEST_BIN; verifies inert credential preflight"]
async fn websocket_missing_credentials_are_rejected_without_opening_a_connection() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut bundle = workflow(
        &format!("ws://{}", listener.local_addr().unwrap()),
        WebSocketPayload::Text {
            content: "private-frame".into(),
        },
        5000,
    );
    let mut definition: RequestDefinition =
        serde_json::from_value(bundle["data"]["requests"][0]["definition"].clone()).unwrap();
    let ProtocolDefinition::Websocket(input) = &mut definition.protocol else {
        panic!()
    };
    input.security.authentication = Some(
        rustman_application::domain::authentication::SessionAuthorization::ApiKey(
            Default::default(),
        ),
    );
    bundle["data"]["requests"][0]["definition"] = serde_json::to_value(definition).unwrap();
    let text = bundle.to_string();
    let inspection = rustman_application::workflow_bundle::inspect(&text).unwrap();
    assert_eq!(
        inspection.profile_inputs[0][0].kind,
        rustman_application::runner::preflight::RequirementKind::ApiKey
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workflow.json");
    std::fs::write(&path, text).unwrap();
    let mut cmd = tokio::process::Command::new(CLI);
    cmd.arg("--storage-worker")
        .arg(std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").unwrap())
        .arg("run-bundle")
        .arg("--input")
        .arg(path)
        .kill_on_drop(true);
    let output = invoke(cmd, None).await;
    assert_eq!(output.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("private-frame"));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
}
