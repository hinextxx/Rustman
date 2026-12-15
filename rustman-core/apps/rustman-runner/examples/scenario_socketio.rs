//! Real Socket.IO namespaces exercise ACK provenance and correlated event checks.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{ProtocolDefinition, RequestDefinition, SocketIoDefinition},
        runner_rules::{Assertion, StepRules},
        scenario::{
            BindingSource, ScenarioProfile, ScenarioStep, SocketIoReply, StepAction, StepBinding,
        },
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use socketioxide::{
    extract::{AckSender, Data, SocketRef},
    SocketIo,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::Notify};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-socketio")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let result = exercise(&owner, &root).await;
    owner.close().await;
    result?;
    println!("PASS: real Socket.IO ACK and event scenarios, wrong-correlation filtering, ACK spoof rejection, business failure, deadline, cancellation and no replay; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    let services = rustman_runner_host::local_fixtures();
    let instance = services
        .start(rustman_simulator_api::SimulatorProfile::loopback(
            rustman_simulator_api::SimulatorKind::SocketIo,
        ))
        .await?;
    let result = run(
        owner,
        root,
        "simulator",
        &format!("http://{}", instance.bound_address),
        Arc::new(Notify::new()),
    )
    .await;
    services.shutdown().await?;
    drop(TcpListener::bind(instance.bound_address).await?);
    result?;
    for mode in [
        "event",
        "failed-check",
        "spoof-ack",
        "wrong-correlation",
        "cancel",
        "disconnect",
        "invalid-command",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let (layer, io) = SocketIo::new_layer();
        let connections = Arc::new(AtomicUsize::new(0));
        let emits = Arc::new(AtomicUsize::new(0));
        let connected = connections.clone();
        let received = emits.clone();
        let ready = Arc::new(Notify::new());
        let notice = ready.clone();
        io.ns("/", move |socket: SocketRef| {
            connected.fetch_add(1, Ordering::SeqCst);
            let received = received.clone();
            let notice = notice.clone();
            socket.on(
                "command",
                move |socket: SocketRef, Data::<serde_json::Value>(value), ack: AckSender| {
                    received.fetch_add(1, Ordering::SeqCst);
                    match mode {
                        "event" | "wrong-correlation" => {
                            let _ = socket.emit(
                                "completed",
                                &serde_json::json!({"correlation_id":"stale","ok":true}),
                            );
                            if mode == "event" {
                                let _ = socket.emit("completed", &value);
                            }
                        }
                        "failed-check" => {
                            let _ = ack.send(&serde_json::json!({"ok":false}));
                        }
                        "spoof-ack" => {
                            let _ = socket.emit("command (ack)", &serde_json::json!({"ok":true}));
                        }
                        "disconnect" => {
                            let _ = socket.disconnect();
                        }
                        _ => {}
                    }
                    notice.notify_one();
                },
            );
        });
        let stop = CancellationToken::new();
        let closed = stop.clone();
        let server = AbortOnDropHandle::new(tokio::spawn(async move {
            axum::serve(listener, axum::Router::new().layer(layer))
                .with_graceful_shutdown(closed.cancelled_owned())
                .await
        }));
        let outcome = run(owner, root, mode, &format!("http://{address}"), ready).await;
        io.close().await;
        stop.cancel();
        server.await??;
        assert_eq!(
            connections.load(Ordering::SeqCst),
            if mode == "invalid-command" { 0 } else { 1 },
            "Unexpected reconnect"
        );
        assert_eq!(
            emits.load(Ordering::SeqCst),
            if mode == "invalid-command" { 0 } else { 1 },
            "Unexpected publish replay"
        );
        drop(TcpListener::bind(address).await?);
        outcome?;
    }
    Ok(())
}
async fn run(
    owner: &TursoStorageClient,
    root: &Path,
    mode: &str,
    url: &str,
    ready: Arc<Notify>,
) -> Result<()> {
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), format!("Socket.IO {mode}")).await?;
    let collection = workspace
        .create_collection(None, "Socket.IO scenarios".into())
        .await?
        .value
        .id;
    let request = workspace
        .create_definition(RequestDefinition::new(
            "Saved socket",
            ProtocolDefinition::SocketIo(SocketIoDefinition {
                url: url.into(),
                event: "{{event}}".into(),
                message: if mode == "invalid-command" {
                    "{\"correlation_id\":\"old\",\"ok\":true}".into()
                } else {
                    "{\"correlation_id\":\"{{STEP_CORRELATION_ID}}\",\"ok\":true}".into()
                },
                ..Default::default()
            }),
        ))
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    let use_event = matches!(mode, "event" | "wrong-correlation" | "invalid-command");
    let reply = |event: &str| {
        StepAction::SocketIoEvent(SocketIoReply {
            event: event.into(),
            command_pointer: "/correlation_id".into(),
            reply_pointer: "/0/correlation_id".into(),
        })
    };
    let step = |name: &str, event: &str, action| ScenarioStep {
        id: StepId::new(),
        name: name.into(),
        source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(request),
        action,
        bindings: vec![StepBinding {
            name: "event".into(),
            source: BindingSource::Literal(event.into()),
        }],
        rules: StepRules {
            assertions: vec![Assertion::Equals {
                pointer: "/0/ok".into(),
                value: true.into(),
            }],
            extractors: vec![],
        },
    };
    let steps = if mode == "simulator" {
        vec![
            step(
                "Check ACK",
                "message-with-ack",
                StepAction::SocketIoAck { timeout_ms: 1000 },
            ),
            step("Check event", "echo", reply("echo")),
        ]
    } else {
        vec![step(
            "Check reply",
            "command",
            if use_event {
                reply("completed")
            } else {
                StepAction::SocketIoAck { timeout_ms: 30000 }
            },
        )]
    };
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("Socket.IO {mode}"),
        collection,
        environment: None,
        options: RunOptions {
            iterations: if mode == "simulator" { 2 } else { 1 },
            timeout_ms: 1500,
            ..Default::default()
        },
        steps,
    };
    let mut captured = workspace.capture_scenario(profile, None).await?;
    let preparation = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(Default::default(), &preparation.authentication, false)?;
    let executor = rustman_runner_host::executor(
        rustman_runner_host::grpc_service(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation,
    );
    let token = CancellationToken::new();
    let cancel = token.clone();
    let should_cancel = mode == "cancel";
    let interrupt = AbortOnDropHandle::new(tokio::spawn(async move {
        if should_cancel {
            ready.notified().await;
            cancel.cancel();
        }
    }));
    let id = ExecutionId::new();
    let (progress, _) = tokio::sync::watch::channel(RunProgress {
        id,
        total: captured.total(),
        completed: 0,
        active: None,
    });
    let report = captured.run(id, 1, &executor, token, progress).await;
    interrupt.await?;
    match mode {
        "simulator" | "event" => assert_eq!(
            report.report.status,
            RunStatus::Completed,
            "{:?}",
            report.report
        ),
        "spoof-ack" | "wrong-correlation" => {
            assert_eq!(report.report.results[0].status, StepStatus::TimedOut)
        }
        "cancel" => assert_eq!(report.report.results[0].status, StepStatus::Canceled),
        _ => assert_eq!(report.report.results[0].status, StepStatus::Failed),
    }
    if mode == "failed-check" {
        assert_eq!(report.report.results[0].failed_tests, 1);
    }
    assert!(
        report
            .report
            .results
            .iter()
            .all(|r| !r.detail.contains("not acknowledged")),
        "Runtime cleanup failed"
    );
    tokio::fs::write(root.join(format!("{mode}.json")), report.export()?).await?;
    Ok(())
}
