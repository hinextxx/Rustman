//! Real HTTP/SSE fixture verifies readiness, early buffering and listener cleanup.
#[path="support/portable_example.rs"]
mod portable_example;
use axum::{
    extract::State,
    http::StatusCode,
    response::{
        sse::{Event, Sse},
        IntoResponse, Response,
    },
    routing::get,
    Json, Router,
};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{HttpDefinition, ProtocolDefinition, RequestDefinition, SseDefinition},
        runner_rules::{Assertion, Extractor, StepRules},
        scenario::{EventMatch, ScenarioProfile, ScenarioStep, SseListen, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{scenario::scopes::Cleanup, RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    convert::Infallible,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::broadcast};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[derive(Clone)]
struct Fixture {
    mode: &'static str,
    bus: broadcast::Sender<String>,
    opened: Arc<AtomicUsize>,
    active: Arc<AtomicUsize>,
    commands: Arc<AtomicUsize>,
    end: CancellationToken,
}
struct Active(Arc<AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
async fn events(State(state): State<Fixture>) -> Response {
    state.opened.fetch_add(1, Ordering::SeqCst);
    if state.mode == "reject" {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    state.active.fetch_add(1, Ordering::SeqCst);
    let stream = futures_util::stream::unfold(
        (
            state.bus.subscribe(),
            state.end.clone(),
            Active(state.active.clone()),
        ),
        |(mut receiver, end, guard)| async move {
            let message = tokio::select! {biased; ()=end.cancelled()=>return None, message=receiver.recv()=>message.ok()?};
            Some((
                Ok::<_, Infallible>(Event::default().event("completed").data(message)),
                (receiver, end, guard),
            ))
        },
    );
    Sse::new(stream).into_response()
}
async fn trigger(State(state): State<Fixture>) -> Json<serde_json::Value> {
    assert!(
        state.active.load(Ordering::SeqCst) > 0,
        "HTTP ran before SSE listener readiness"
    );
    let sequence = state.commands.fetch_add(1, Ordering::SeqCst);
    let job = format!("job-{sequence}");
    let _ = state
        .bus
        .send(serde_json::json!({"job":"stale-job","ok":true}).to_string());
    if matches!(state.mode, "pass" | "failed-check") {
        let _ = state
            .bus
            .send(serde_json::json!({"job":job,"ok":state.mode=="pass"}).to_string());
    }
    if state.mode == "overflow" {
        for _ in 0..300 {
            let _ = state.bus.send("{\"job\":\"noise\"}".into());
        }
    }
    if state.mode == "end" {
        state.end.cancel();
    }
    // The completion is published before the trigger response is delivered.
    Json(serde_json::json!({"job":job}))
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-sse-completion")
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
    println!("PASS: SSE readiness before HTTP, buffered correlated completion, repeated iteration isolation, mismatch, deadline, cancellation, no retry, overflow and acknowledged cleanup; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    for mode in [
        "pass",
        "failed-check",
        "timeout",
        "lifetime",
        "cancel",
        "reject",
        "end",
        "overflow",
    ] {
        let fixture = Fixture {
            mode,
            bus: broadcast::channel(1024).0,
            opened: Default::default(),
            active: Default::default(),
            commands: Default::default(),
            end: CancellationToken::new(),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let stop = CancellationToken::new();
        let server_stop = stop.clone();
        let app = Router::new()
            .route("/events", get(events))
            .route("/trigger", get(trigger))
            .with_state(fixture.clone());
        let server = AbortOnDropHandle::new(tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(server_stop.cancelled_owned())
                .await
        }));
        let outcome = run_case(owner, root, mode, address, &fixture).await;
        fixture.end.cancel();
        stop.cancel();
        server.await??;
        drop(TcpListener::bind(address).await?);
        outcome?;
    }
    Ok(())
}
async fn run_case(
    owner: &TursoStorageClient,
    root: &Path,
    mode: &str,
    address: std::net::SocketAddr,
    fixture: &Fixture,
) -> Result<()> {
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), format!("SSE {mode}")).await?;
    let collection = workspace
        .create_collection(None, "Async jobs".into())
        .await?
        .value
        .id;
    let stream = workspace
        .create_definition(RequestDefinition::new(
            "Completion stream",
            ProtocolDefinition::Sse(SseDefinition {
                url: format!("http://{address}/events"),
                event_type: "completed".into(),
                ..Default::default()
            }),
        ))
        .await?;
    workspace.save_request(stream, Some(collection)).await?;
    let http = workspace
        .create_definition(RequestDefinition::new(
            "Start job",
            ProtocolDefinition::Http(HttpDefinition {
                url: format!("http://{address}/trigger"),
                ..Default::default()
            }),
        ))
        .await?;
    workspace.save_request(http, Some(collection)).await?;
    assert!(
        workspace
            .capture_run(collection, &[stream], None, RunOptions::default(), None)
            .await
            .is_err(),
        "Quick runner must not infer a streaming action"
    );
    let mut steps = vec![
        ScenarioStep {
            id: StepId::new(),
            name: "Open listener".into(),
            source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(stream),
            action: StepAction::SseListen(SseListen {
                scope: "jobs".into(),
                lifetime_ms: if mode == "lifetime" { 300 } else { 5000 },
            }),
            bindings: vec![],
            rules: Default::default(),
        },
        ScenarioStep {
            id: StepId::new(),
            name: "Trigger HTTP".into(),
            source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(http),
            action: StepAction::Request,
            bindings: vec![],
            rules: StepRules {
                assertions: vec![Assertion::Status { code: 200 }],
                extractors: vec![Extractor {
                    pointer: "/job".into(),
                    variable: "job_id".into(),
                }],
            },
        },
        ScenarioStep {
            id: StepId::new(),
            name: "Wait for completion".into(),
            source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(stream),
            action: StepAction::AwaitEvent(EventMatch {
                scope: "jobs".into(),
                pointer: "/job".into(),
                variable: "job_id".into(),
            }),
            bindings: vec![],
            rules: StepRules {
                assertions: vec![Assertion::Equals {
                    pointer: "/ok".into(),
                    value: true.into(),
                }],
                extractors: vec![],
            },
        },
    ];
    if mode == "pass" {
        steps.push(ScenarioStep {
            id: StepId::new(),
            name: "Close listener".into(),
            source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(stream),
            action: StepAction::CloseListener {
                scope: "jobs".into(),
            },
            bindings: vec![],
            rules: Default::default(),
        });
    }
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("Async completion {mode}"),
        collection,
        environment: None,
        options: RunOptions {
            iterations: if mode == "pass" { 2 } else { 1 },
            timeout_ms: 1500,
            ..Default::default()
        },
        steps,
    };
    let (mut captured, runtime_inputs) = if matches!(mode, "pass" | "failed-check") {
            portable_example::capture(owner, &workspace, profile, root, &format!("http-sse-completion-{mode}")).await?
        } else { (workspace.capture_scenario(profile, None).await?, Default::default()) };
    let preparation = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(runtime_inputs, &preparation.authentication, false)?;
    let executor = rustman_runner_host::executor(
        rustman_runner_host::grpc_service(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation,
    );
    let id = ExecutionId::new();
    let (progress, mut rx) = tokio::sync::watch::channel(RunProgress {
        id,
        total: captured.total(),
        completed: 0,
        active: None,
    });
    let token = CancellationToken::new();
    let cancel = token.clone();
    let should_cancel = mode == "cancel";
    let interrupt = AbortOnDropHandle::new(tokio::spawn(async move {
        if should_cancel {
            loop {
                if rx.borrow_and_update().active.as_deref() == Some("Wait for completion") {
                    cancel.cancel();
                    break;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        }
    }));
    let report = captured.run(id, 1, &executor, token, progress).await;
    interrupt.await?;
    assert!(!report.cleanup.is_empty());
    assert!(report
        .cleanup
        .iter()
        .all(|c| c.outcome == Cleanup::Acknowledged));
    match mode {
        "pass" => {
            assert_eq!(report.report.status, RunStatus::Completed);
            assert_eq!(report.cleanup.len(), 2);
            assert_eq!(fixture.commands.load(Ordering::SeqCst), 2);
        }
        "reject" => {
            assert_eq!(report.report.results[0].status, StepStatus::Failed);
            assert_eq!(fixture.commands.load(Ordering::SeqCst), 0);
        }
        "cancel" => assert_eq!(report.report.results[2].status, StepStatus::Canceled),
        "timeout" | "lifetime" => assert_eq!(report.report.results[2].status, StepStatus::TimedOut),
        _ => assert_eq!(report.report.results[2].status, StepStatus::Failed),
    }
    assert_eq!(
        fixture.opened.load(Ordering::SeqCst),
        if mode == "pass" { 2 } else { 1 },
        "Unexpected reconnect"
    );
    // Let the HTTP peer observe the acknowledged client-side close, without a fixed sleep.
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.active.load(Ordering::SeqCst) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    tokio::fs::write(root.join(format!("{mode}.json")), report.export()?).await?;
    Ok(())
}
