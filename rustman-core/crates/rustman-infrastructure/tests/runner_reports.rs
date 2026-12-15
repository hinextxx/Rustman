//! Production-worker persistence of bounded terminal summaries, without execution ports.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{CollectionId, ExecutionId, RequestId},
    runner::{RunOptions, RunReport, RunStatus, StepResult, StepStatus, reports::export_report},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn runner_reports_survive_turso_restart_without_execution() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let directory =
        std::env::temp_dir().join(format!("rustman-runner-reports-{}", ExecutionId::new()));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("test.db");
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let workspace = DesktopWorkspace::create(Arc::new(owner.clone()), "Runner restart".into())
        .await
        .unwrap();
    let id = workspace.workspace_id();
    let mut report = RunReport {
        dataset_rows: 0,
        version: 1,
        id: ExecutionId::new(),
        workspace: id,
        collection: CollectionId::new(),
        name: "Fixture".into(),
        started_at_ms: 1,
        elapsed_ms: 2,
        options: RunOptions::default(),
        status: RunStatus::Completed,
        results: vec![StepResult {
            dataset_row: None,
            rules: vec![],
            protocol: Default::default(),
            grpc_status: None,
            request_id: RequestId::new(),
            name: "GET fixture".into(),
            iteration: 1,
            status: StepStatus::Passed,
            http_status: Some(200),
            elapsed_ms: 2,
            passed_tests: 1,
            failed_tests: 0,
            detail: "HTTP and assertions passed".into(),
        }],
    };
    let mut graphql = report.results[0].clone();
    graphql.request_id = RequestId::new();
    graphql.name = "GraphQL query".into();
    graphql.protocol = rustman_application::runner::RunProtocol::Graphql;
    graphql.detail = "GraphQL response passed without errors".into();
    let mut grpc = graphql.clone();
    grpc.request_id = RequestId::new();
    grpc.name = "Unary gRPC".into();
    grpc.protocol = rustman_application::runner::RunProtocol::Grpc;
    grpc.http_status = None;
    grpc.grpc_status = Some(0);
    grpc.detail = "Unary gRPC completed with OK".into();
    report.results.extend([graphql, grpc]);
    for _ in 0..12 {
        report.id = ExecutionId::new();
        workspace.save_run_report(&report).await.unwrap();
    }
    let expected = workspace.recent_runs().await.unwrap();
    assert_eq!(expected.len(), 10);
    owner.close().await;
    drop(workspace);
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let workspace = DesktopWorkspace::load(id, Arc::new(owner.clone()))
        .await
        .unwrap();
    let actual = workspace.recent_runs().await.unwrap();
    assert_eq!(actual, expected);
    assert_eq!(
        export_report(&actual[0]).unwrap(),
        export_report(&report).unwrap()
    );
    assert!(
        workspace
            .projection()
            .await
            .unwrap()
            .open_requests
            .is_empty()
    );
    owner.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
