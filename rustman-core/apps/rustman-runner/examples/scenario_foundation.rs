//! Standalone qualification: real Turso ownership and repeated HTTP request steps.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{HttpDefinition, ProtocolDefinition, RequestDefinition},
        runner_rules::{Assertion, StepRules},
        scenario::{BindingSource, ScenarioProfile, ScenarioStep, StepAction, StepBinding},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await??;
    Ok(())
}
async fn qualify() -> Result<(), Box<dyn std::error::Error>> {
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?);
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-foundation")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &target.join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let outcome = exercise(&owner, &root).await;
    owner.close().await;
    outcome?;
    println!("PASS: scenario identity, immutable saved capture, repeated request bindings/rules, stale save and real Turso reload; {}", root.display());
    Ok(())
}
async fn exercise(
    owner: &TursoStorageClient,
    root: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let server = LocalHttpServer::spawn(2, |index, request| {
        let path = if index == 0 { "/first" } else { "/second" };
        assert!(request.starts_with(format!("GET {path} ").as_bytes()));
        LocalHttpResponse::json(format!(r#"{{"index":{index}}}"#))
    })
    .await;
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "Scenario qualification".into()).await?;
    let collection = workspace
        .create_collection(None, "Repeated requests".into())
        .await?
        .value
        .id;
    let request = workspace
        .create_definition(RequestDefinition::new(
            "Saved request",
            ProtocolDefinition::Http(HttpDefinition {
                url: server.url("/{{path}}"),
                ..Default::default()
            }),
        ))
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: "Independent repeated steps".into(),
        collection,
        environment: None,
        options: RunOptions::default(),
        steps: ["first", "second"]
            .iter()
            .enumerate()
            .map(|(index, path)| ScenarioStep {
                id: StepId::new(),
                name: format!("Step {path}"),
                source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(request),
                action: StepAction::Request,
                bindings: vec![StepBinding {
                    name: "path".into(),
                    source: BindingSource::Literal((*path).into()),
                }],
                rules: StepRules {
                    assertions: vec![Assertion::Equals {
                        pointer: "/index".into(),
                        value: serde_json::json!(index),
                    }],
                    extractors: vec![],
                },
            })
            .collect(),
    };
    let saved = workspace.save_scenario(profile.clone(), None, None).await?;
    assert!(workspace
        .save_scenario(profile.clone(), None, None)
        .await
        .is_err());
    let mut bad = profile.clone();
    bad.steps[1].id = bad.steps[0].id;
    assert!(workspace.capture_scenario(bad, None).await.is_err());
    let mut bad = profile.clone();
    bad.steps[0].action = StepAction::MqttPublish;
    assert!(workspace.capture_scenario(bad, None).await.is_err());
    let mut captured = workspace.capture_scenario(profile.clone(), None).await?;
    let mut definition = workspace.opened_request(request).unwrap().definition;
    if let ProtocolDefinition::Http(http) = &mut definition.protocol {
        http.url = "http://127.0.0.1:1/changed".into();
    }
    let revision = workspace.opened_request(request).unwrap().edit_revision;
    workspace
        .edit_request(request, revision, definition)
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    let prep = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(Default::default(), &prep.authentication, false)?;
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
    assert_eq!(report.report.status, RunStatus::Completed);
    assert_ne!(report.steps[0].step_id, report.steps[1].step_id);
    assert_eq!(report.steps[0].request_id, report.steps[1].request_id);
    assert!(report
        .report
        .results
        .iter()
        .all(|r| r.passed_tests == 1 && r.failed_tests == 0));
    tokio::fs::write(root.join("report.json"), report.export()?).await?;
    workspace.scenario_reports().save(&report).await?;
    let reopened =
        DesktopWorkspace::load(workspace.workspace_id(), Arc::new(owner.clone())).await?;
    let loaded = reopened.scenario_repository().list().await?;
    assert_eq!(loaded.revision, saved.revision);
    assert_eq!(loaded.profiles[0], profile);
    let latest = reopened.scenario_reports().latest().await?.unwrap();
    assert_eq!(latest.report, report.report);
    assert_eq!(latest.steps[0].step_id, report.steps[0].step_id);
    assert_eq!(latest.steps[1].step_id, report.steps[1].step_id);
    for _ in 0..12 {
        let mut summary = report.clone();
        summary.report.id = ExecutionId::new();
        reopened.scenario_reports().save(&summary).await?;
    }
    let history = reopened.scenario_reports().list().await?;
    assert_eq!(history.len(), 10);
    reopened.scenario_reports().save(&history[0]).await?;
    assert_eq!(reopened.scenario_reports().list().await?.len(), 10);
    let mut conflict = history[0].clone();
    conflict.report.name = "Conflicting summary".into();
    assert!(reopened.scenario_reports().save(&conflict).await.is_err());
    server.finish().await;
    Ok(())
}
