//! CSV-to-HTTP process acceptance using real Turso and loopback traffic.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{HttpBody, HttpDefinition, HttpMethod, ProtocolDefinition, RequestDefinition},
        runner_rules::{Assertion, StepRules},
        scenario::{BindingSource, ScenarioProfile, ScenarioSource, ScenarioStep, StepAction, StepBinding},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{inputs::csv_dataset::CsvDataset, RunOptions, RunProgress, RunStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}
async fn qualify() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-dataset").join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged"),
        &root.join("workspace.db"), StorageLimits::default(),
    ).await?;
    let outcome = exercise(&owner, &root).await;
    owner.close().await;
    outcome?;
    println!("PASS: CSV strings/mapping -> HTTP traffic -> redacted Turso report/reload; {}", root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let source = "device,payload,unused,label,self\n00042,\"private,dataset\nline\",,first,one\n18446744073709551615,\"caf\u{00e9}\",ignored,second,two\n";
    tokio::fs::write(root.join("dataset.csv"), source).await?;
    let bytes = rustman_application::payloads::read_file(&root.join("dataset.csv"))?;
    let csv = CsvDataset::parse(&bytes)?;
    let allowed = vec!["DEVICE".into(), "PAYLOAD".into(), "RUN_LABEL".into(), "SELF".into()];
    let mapping = vec![Some("DEVICE".into()), Some("PAYLOAD".into()), None, Some("RUN_LABEL".into()), Some("SELF".into())];
    let inputs = csv.map(&mapping, &allowed)?;
    let traffic = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = traffic.clone();
    let server = LocalHttpServer::spawn(2, move |index, request| {
        observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (id, body) = if index == 0 { ("00042", "private,dataset\nline") }
            else { ("18446744073709551615", "caf\u{00e9}") };
        assert!(request.starts_with(format!("POST /{id} ").as_bytes()));
        assert!(request.ends_with(body.as_bytes()));
        LocalHttpResponse::json("{\"accepted\":true}")
    }).await;
    let mut workspace = DesktopWorkspace::create(Arc::new(owner.clone()), "CSV acceptance".into()).await?;
    let collection = workspace.create_collection(None, "Dataset collection".into()).await?.value.id;
    let request = workspace.create_definition(RequestDefinition::new("CSV echo", ProtocolDefinition::Http(HttpDefinition {
        method: HttpMethod::Post, url: server.url("/{{DEVICE}}"),
        body: HttpBody::Text { content: "{{PAYLOAD}}".into(), media_type: Some("text/plain".into()) },
        ..Default::default()
    }))).await?;
    workspace.save_request(request, Some(collection)).await?;
    let profile = ScenarioProfile { version: 1, id: RunProfileId::new(), name: "CSV execution".into(), collection,
        environment: None, options: RunOptions::default(), steps: vec![ScenarioStep {
            id: StepId::new(), name: "Send dataset row".into(), source: ScenarioSource::SavedRequest(request), action: StepAction::Request,
            bindings: vec![
                StepBinding { name: "AUDIT".into(), source: BindingSource::Variable("RUN_LABEL".into()) },
                StepBinding { name: "SELF".into(), source: BindingSource::Variable("SELF".into()) },
            ], rules: StepRules { assertions: vec![Assertion::Equals { pointer: "/accepted".into(), value: serde_json::json!(true) }], extractors: vec![] },
        }] };
    workspace.save_scenario(profile.clone(), None, None).await?;
    let mut captured = workspace.capture_scenario(profile.clone(), None).await?;
    let mut prep = rustman_application::preparation::PreparationOptions::default();
    let review = captured.review(&prep)?;
    assert_eq!(review.steps.len(), 1);
    assert_eq!(review.missing.len(), 4);
    let needs = captured.runtime_input_requirements(&prep.authentication)?;
    assert!(needs.iter().any(|r| r.binding.as_deref() == Some("RUN_LABEL") && r.required));
    assert!(needs.iter().any(|r| r.binding.as_deref() == Some("SELF") && r.required));
    assert!(!format!("{review:?}").contains("private,dataset"));
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(traffic.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(captured.bind_inputs(Default::default(), &prep.authentication, false).is_err());
    let mut incomplete = inputs.clone();
    incomplete.dataset[1].variables.retain(|v| v.name != "RUN_LABEL");
    assert!(captured.bind_inputs(incomplete, &prep.authentication, false).is_err());
    assert_eq!(traffic.load(std::sync::atomic::Ordering::SeqCst), 0);
    prep.authentication = captured.bind_inputs(inputs, &prep.authentication, false)?;
    let executor = rustman_runner_host::executor(rustman_runner_host::grpc_service(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()), prep);
    let id = ExecutionId::new();
    let (progress, _) = tokio::sync::watch::channel(RunProgress { id, total: captured.total(), completed: 0, active: None });
    let report = captured.run(id, 1, &executor, CancellationToken::new(), progress).await;
    assert_eq!(report.report.status, RunStatus::Completed);
    assert_eq!(report.report.dataset_rows, 2);
    assert_eq!(report.report.results.len(), 2);
    assert_eq!(report.diagnostics.len(), 2);
    assert!(report.diagnostics.iter().all(|d| d.failure == rustman_application::runner::diagnostics::FailureStage::None
        && d.cleanup == Some(rustman_application::runner::scenario::scopes::Cleanup::Acknowledged)));
    assert!(report.report.results.iter().all(|r| r.passed_tests == 1 && r.failed_tests == 0));
    let exported = report.export()?;
    assert!(!exported.contains("private,dataset") && !exported.contains("18446744073709551615"));
    tokio::fs::write(root.join("report.json"), exported).await?;
    workspace.scenario_reports().save(&report).await?;
    let reopened = DesktopWorkspace::load(workspace.workspace_id(), Arc::new(owner.clone())).await?;
    assert_eq!(reopened.scenario_repository().list().await?.profiles[0], profile);
    assert_eq!(reopened.scenario_reports().latest().await?.unwrap().report, report.report);
    server.finish().await;
    Ok(())
}
