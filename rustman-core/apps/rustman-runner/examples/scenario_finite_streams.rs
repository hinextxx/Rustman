//! Real local GraphQL and gRPC services qualify finite prefixes and teardown.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{GraphqlDefinition, GrpcDefinition, ProtocolDefinition, RequestDefinition},
        runner_rules::{Assertion, Extractor, StepRules},
        scenario::{ScenarioProfile, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_application::protocol::grpc::GrpcConnection;
use rustman_simulator_api::{SimulatorConfig, SimulatorKind, SimulatorProfile};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(120), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-finite-streams")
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
    println!("PASS: real GraphQL subscriptions and gRPC server-stream prefixes, per-message checks, short/error streams, budgets, deadline, Stop and local shutdown; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    for kind in [SimulatorKind::Graphql, SimulatorKind::Grpc] {
        for mode in [
            "prefix",
            "failed-check",
            "short",
            "error",
            "deadline",
            "cancel",
            "budget",
        ] {
            if kind == SimulatorKind::Graphql && mode == "budget" {
                continue;
            }
            let services = rustman_runner_host::local_fixtures();
            let mut profile = SimulatorProfile::loopback(kind);
            if let SimulatorConfig::Grpc(config) = &mut profile.config {
                config.stream_count = if mode == "short" { 1 } else { 100 };
                config.interval_ms = if matches!(mode, "deadline" | "cancel") {
                    1000
                } else {
                    10
                };
                if mode == "error" {
                    config.status_code = 7
                }
            }
            let instance = services.start(profile).await?;
            let outcome = run(owner, root, kind, mode, instance.bound_address).await;
            services.shutdown().await?;
            drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
            outcome?;
        }
    }
    Ok(())
}
async fn run(
    owner: &TursoStorageClient,
    root: &Path,
    kind: SimulatorKind,
    mode: &str,
    address: std::net::SocketAddr,
) -> Result<()> {
    let grpc = rustman_runner_host::grpc_service();
    let mut workspace = DesktopWorkspace::create(
        Arc::new(owner.clone()),
        format!("Finite {} {mode}", kind.label()),
    )
    .await?;
    let collection = workspace
        .create_collection(None, "Finite prefixes".into())
        .await?
        .value
        .id;
    let messages = if mode == "budget" { 100 } else { 3 };
    let (protocol, action, pointer) = if kind == SimulatorKind::Graphql {
        let query = if mode == "error" {
            "subscription { missingField }".to_string()
        } else {
            format!(
                "subscription {{ ticks(count: {}, intervalMs: {}) {{ sequence message }} }}",
                if mode == "short" { 1 } else { 100 },
                if matches!(mode, "deadline" | "cancel") {
                    1000
                } else {
                    10
                }
            )
        };
        (
            ProtocolDefinition::Graphql(GraphqlDefinition {
                url: format!("http://{address}/graphql"),
                query,
                ..Default::default()
            }),
            StepAction::GraphqlSubscription { messages },
            "/data/ticks/sequence",
        )
    } else {
        let schema = grpc
            .discover(GrpcConnection {
                endpoint: format!("http://{address}"),
                metadata: vec![],
                timeout_ms: 5000,
                security: Default::default(),
            })
            .await?;
        (ProtocolDefinition::Grpc(GrpcDefinition {endpoint:format!("http://{address}"),method:"/rustman.inspection.Inspection/Watch".into(),descriptors:schema.descriptors,message:serde_json::json!({"text":if mode=="budget"{"x".repeat(20_000)}else{"sensitive-stream-input".into()}}).to_string(),..Default::default()}),StepAction::GrpcServerStream {messages},"/sequence")
    };
    let request = workspace
        .create_definition(RequestDefinition::new("Saved finite stream", protocol))
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("{} {mode}", kind.label()),
        collection,
        environment: None,
        options: RunOptions {
            iterations: if mode == "prefix" { 2 } else { 1 },
            timeout_ms: if mode == "deadline" { 200 } else { 5000 },
            ..Default::default()
        },
        steps: vec![ScenarioStep {
            id: StepId::new(),
            name: "Inspect finite messages".into(),
            source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(request),
            action,
            bindings: vec![],
            rules: StepRules {
                assertions: vec![if mode == "failed-check" {
                    Assertion::Equals {
                        pointer: pointer.into(),
                        value: 999.into(),
                    }
                } else {
                    Assertion::Exists {
                        pointer: pointer.into(),
                    }
                }],
                extractors: vec![Extractor {
                    pointer: pointer.into(),
                    variable: "last_sequence".into(),
                }],
            },
        }],
    };
    let saved = workspace
        .save_scenario(profile.clone(), None, Some(&grpc))
        .await?;
    assert_eq!(saved.profiles.len(), 1);
    let mut invalid = profile.clone();
    invalid.steps[0].action = StepAction::Request;
    assert!(workspace
        .capture_scenario(invalid, Some(&grpc))
        .await
        .is_err());
    let mut invalid = profile.clone();
    invalid.steps[0]
        .rules
        .assertions
        .push(Assertion::Status { code: 0 });
    assert!(workspace
        .capture_scenario(invalid, Some(&grpc))
        .await
        .is_err());
    let mut captured = workspace.capture_scenario(profile, Some(&grpc)).await?;
    let preparation = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(Default::default(), &preparation.authentication, false)?;
    let executor = rustman_runner_host::executor(
        grpc.clone(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation,
    );
    let cancellation = CancellationToken::new();
    let token = cancellation.clone();
    let cancel_task = tokio::spawn({
        let cancel = token.clone();
        let stop = mode == "cancel";
        async move {
            if stop {
                tokio::time::sleep(Duration::from_millis(150)).await;
                cancel.cancel();
            }
        }
    });
    let id = ExecutionId::new();
    let (progress, _) = tokio::sync::watch::channel(RunProgress {
        id,
        total: captured.total(),
        completed: 0,
        active: None,
    });
    let report = captured.run(id, 1, &executor, cancellation, progress).await;
    cancel_task.await?;
    let expected = match mode {
        "prefix" => StepStatus::Passed,
        "deadline" => StepStatus::TimedOut,
        "cancel" => StepStatus::Canceled,
        _ => StepStatus::Failed,
    };
    assert_eq!(
        report.report.results[0].status,
        expected,
        "{} {mode}: {:?}",
        kind.label(),
        report.report
    );
    if mode == "prefix" {
        assert_eq!(report.report.status, RunStatus::Completed);
        assert!(report
            .report
            .results
            .iter()
            .all(|row| row.passed_tests == 3));
    }
    if mode == "budget" {
        assert!(report.report.results[0].detail.contains("1 MiB"));
    }
    report.validate()?;
    let text = report.export()?;
    assert!(!text.contains("sensitive-stream-input"));
    workspace.scenario_reports().save(&report).await?;
    tokio::fs::write(root.join(format!("{}-{mode}.json", kind.label())), text).await?;
    grpc.shutdown().await?;
    Ok(())
}
