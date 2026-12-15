use rustman_simulator_api::{SimulatorConfig, SimulatorKind, SimulatorProfile};
// Real CoAP lifecycle qualification through the authored scenario boundary.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{CoapDefinition, CoapMethod, ProtocolDefinition, RequestDefinition},
        runner_rules::{Assertion, StepRules, TextComparison},
        scenario::{ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-coap")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let services = rustman_runner_host::local_fixtures();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Coap);
    if let SimulatorConfig::Coap(config) = &mut profile.config {
        let mut readonly = config.resources[0].clone();
        readonly.path = "read-only".into();
        readonly.writable = false;
        config.resources.push(readonly);
    }
    let instance = services.start(profile).await?;
    let outcome = exercise(&owner, &root, instance.bound_address).await;
    services.shutdown().await?;
    drop(tokio::net::UdpSocket::bind(instance.bound_address).await?);
    owner.close().await;
    outcome?;
    println!("PASS: real CoAP PUT/GET/DELETE, block-wise bytes, explicit error codes, response mismatch, deadlines, Stop and shutdown; {}",root.display());
    Ok(())
}
async fn exercise(
    owner: &TursoStorageClient,
    root: &Path,
    address: std::net::SocketAddr,
) -> Result<()> {
    let quiet = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    for mode in ["lifecycle", "mismatch", "deadline", "cancel"] {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(owner.clone()), format!("CoAP {mode}")).await?;
        let collection = workspace
            .create_collection(None, "Resources".into())
            .await?
            .value
            .id;
        let payload = "x".repeat(8192);
        let definitions = if mode == "lifecycle" {
            vec![
                (CoapMethod::Put, "hello", "2.04", payload.clone(), None),
                (
                    CoapMethod::Get,
                    "hello",
                    "2.05",
                    String::new(),
                    Some(payload.clone()),
                ),
                (CoapMethod::Delete, "hello", "2.02", String::new(), None),
                (
                    CoapMethod::Get,
                    "hello",
                    "2.05",
                    String::new(),
                    Some(String::new()),
                ),
                (CoapMethod::Get, "missing", "4.04", String::new(), None),
                (CoapMethod::Put, "read-only", "4.05", "denied".into(), None),
            ]
        } else {
            vec![(
                CoapMethod::Get,
                "hello",
                if mode == "mismatch" { "2.04" } else { "2.05" },
                String::new(),
                None,
            )]
        };
        let mut steps = vec![];
        for (index, (method, path, code, payload, expected)) in definitions.into_iter().enumerate()
        {
            let endpoint = if matches!(mode, "deadline" | "cancel") {
                quiet.local_addr()?
            } else {
                address
            };
            let request = workspace
                .create_definition(RequestDefinition::new(
                    format!("Resource {index}"),
                    ProtocolDefinition::Coap(CoapDefinition {
                        url: format!("coap://{endpoint}/{path}"),
                        method,
                        payload: payload.into_bytes(),
                        timeout_ms: 10000,
                        ..Default::default()
                    }),
                ))
                .await?;
            workspace.save_request(request, Some(collection)).await?;
            steps.push(ScenarioStep {
                id: StepId::new(),
                name: format!("Resource {index}"),
                source: ScenarioSource::SavedRequest(request),
                action: StepAction::CoapExchange { code: code.into() },
                bindings: vec![],
                rules: StepRules {
                    assertions: expected
                        .into_iter()
                        .map(|value| Assertion::Text {
                            pointer: None,
                            comparison: TextComparison::Equals,
                            value,
                        })
                        .collect(),
                    extractors: vec![],
                },
            });
        }
        let profile = ScenarioProfile {
            version: 1,
            id: RunProfileId::new(),
            name: format!("CoAP {mode}"),
            collection,
            environment: None,
            options: RunOptions {
                iterations: if mode == "lifecycle" { 2 } else { 1 },
                timeout_ms: if mode == "deadline" { 200 } else { 5000 },
                ..Default::default()
            },
            steps,
        };
        workspace.save_scenario(profile.clone(), None, None).await?;
        let mut invalid = profile.clone();
        invalid.steps[0].action = StepAction::Request;
        assert!(workspace.capture_scenario(invalid, None).await.is_err());
        let mut captured = workspace.capture_scenario(profile, None).await?;
        let preparation = rustman_application::preparation::PreparationOptions::default();
        captured
            .plan_mut()
            .bind_inputs(Default::default(), &preparation.authentication, false)?;
        let grpc = rustman_runner_host::grpc_service();
        let executor = rustman_runner_host::executor(
            grpc.clone(),
            Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
            preparation,
        );
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let task = tokio::spawn(async move {
            if mode == "cancel" {
                tokio::time::sleep(Duration::from_millis(150)).await;
                token.cancel();
            }
        });
        let id = ExecutionId::new();
        let (progress, _) = tokio::sync::watch::channel(RunProgress {
            id,
            total: captured.total(),
            completed: 0,
            active: None,
        });
        let report = captured.run(id, 1, &executor, cancel, progress).await;
        task.await?;
        let expected = match mode {
            "lifecycle" => StepStatus::Passed,
            "deadline" => StepStatus::TimedOut,
            "cancel" => StepStatus::Canceled,
            _ => StepStatus::Failed,
        };
        assert_eq!(
            report.report.results[0].status, expected,
            "{mode}: {:?}",
            report.report
        );
        if mode == "lifecycle" {
            assert_eq!(
                report.report.status,
                RunStatus::Completed,
                "{:?}",
                report.report
            );
            assert_eq!(report.report.results.len(), 12);
        }
        report.validate()?;
        workspace.scenario_reports().save(&report).await?;
        let exported = report.export()?;
        assert!(!exported.contains(&payload));
        tokio::fs::write(root.join(format!("{mode}.json")), exported).await?;
        grpc.shutdown().await?;
    }
    Ok(())
}
