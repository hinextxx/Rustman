//! Reusable HTTP service behavior and explicit client steps, imported before Run.
#[path = "support/portable_example.rs"]
mod portable_example;
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{HttpDefinition, InputRow, ProtocolDefinition, RequestDefinition},
        runner_rules::{Assertion, StepRules},
        scenario::{ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_simulator_api::*;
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
        .join("scenario-http-services")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?);
    let owner = TursoStorageClient::connect(
        &target.join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let services = rustman_runner_host::local_fixtures();
    let mut service = SimulatorProfile::loopback(SimulatorKind::Http);
    let route = |name: &str, path: &str, response: HttpResponseConfig| HttpRouteConfig {
        name: name.into(),
        path: path.into(),
        method: HttpRouteMethod::Get,
        enabled: true,
        response,
    };
    let condition = |name: &str, value: &str| HttpHeaderConfig {
        name: name.into(),
        value: value.into(),
        enabled: true,
    };
    service.config = SimulatorConfig::Http(HttpServerConfig {
        tls: None,
        routes: vec![
            route(
                "Recover in three explicit requests",
                "/sequence",
                HttpResponseConfig {
                    sequence: [503, 503, 200]
                        .into_iter()
                        .map(|status| HttpSequenceStep {
                            status,
                            body: format!("{{\"code\":{status}}}"),
                            delay_ms: 0,
                        })
                        .collect(),
                    ..Default::default()
                },
            ),
            route(
                "Exact conditional response",
                "/conditional",
                HttpResponseConfig {
                    status: 201,
                    body: "{\"matched\":true}".into(),
                    conditions: HttpConditions {
                        query: vec![condition("mode", "ready")],
                        headers: vec![condition("X-Mode", "demo")],
                    },
                    ..Default::default()
                },
            ),
            route(
                "Fallback",
                "/conditional",
                HttpResponseConfig {
                    status: 202,
                    body: "{\"matched\":false}".into(),
                    ..Default::default()
                },
            ),
        ],
    });
    tokio::fs::create_dir(root.join("examples")).await?;
    tokio::fs::write(
        root.join("examples/http-behavior.service.json"),
        serde_json::to_string_pretty(&service)?,
    )
    .await?;
    let instance = services.start(service).await?;
    let result = exercise(&owner, &root, instance.bound_address).await;
    services.shutdown().await?;
    owner.close().await;
    drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
    result?;
    println!(
        "PASS: imported HTTP conditions/sequence example, explicit requests without retries; {}",
        root.display()
    );
    Ok(())
}
async fn exercise(
    owner: &TursoStorageClient,
    root: &Path,
    address: std::net::SocketAddr,
) -> Result<()> {
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "HTTP behavior".into()).await?;
    let collection = workspace
        .create_collection(None, "Service behavior client".into())
        .await?
        .value
        .id;
    let mut steps = vec![];
    for (index, path, status, header) in [
        (1, "/sequence", 503, false),
        (2, "/sequence", 503, false),
        (3, "/sequence", 200, false),
        (4, "/conditional?mode=ready", 201, true),
        (5, "/conditional", 202, false),
    ] {
        let request = workspace
            .create_definition(RequestDefinition::new(
                format!("Explicit request {index}"),
                ProtocolDefinition::Http(HttpDefinition {
                    url: format!("http://{address}{path}"),
                    headers: if header {
                        vec![InputRow {
                            key: "X-Mode".into(),
                            value: "demo".into(),
                            enabled: true,
                        }]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                }),
            ))
            .await?;
        workspace.save_request(request, Some(collection)).await?;
        steps.push(ScenarioStep {
            id: StepId::new(),
            name: format!("Expect {status}"),
            source: ScenarioSource::SavedRequest(request),
            action: StepAction::Request,
            bindings: vec![],
            rules: StepRules {
                assertions: vec![Assertion::Status { code: status }],
                extractors: vec![],
            },
        });
    }
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: "HTTP conditions and recovery sequence".into(),
        collection,
        environment: None,
        options: RunOptions {
            stop_on_failure: false,
            ..Default::default()
        },
        steps,
    };
    let (mut captured, inputs) =
        portable_example::capture(owner, &workspace, profile, root, "http-behavior").await?;
    let prep = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(inputs, &prep.authentication, false)?;
    let executor = rustman_runner_host::executor(
        rustman_runner_host::grpc_service(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        prep,
    );
    let id = ExecutionId::new();
    let (progress, _) = tokio::sync::watch::channel(RunProgress {
        id,
        total: captured.total(),
        completed: 0,
        active: None,
    });
    let report = captured
        .run(id, 1, &executor, CancellationToken::new(), progress)
        .await;
    assert_eq!(
        report.report.status,
        RunStatus::Failed,
        "{:?}",
        report.report
    );
    assert_eq!(report.report.results.len(), 5);
    assert_eq!(
        report
            .report
            .results
            .iter()
            .map(|r| r.http_status)
            .collect::<Vec<_>>(),
        vec![Some(503), Some(503), Some(200), Some(201), Some(202)]
    );
    assert_eq!(
        report
            .report
            .results
            .iter()
            .filter(|r| r.status == rustman_application::runner::StepStatus::Passed)
            .count(),
        3
    );
    tokio::fs::write(root.join("report.json"), report.export()?).await?;
    Ok(())
}
