//! Production Turso restart evidence for reusable finite workflow configuration.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{HttpDefinition, ProtocolDefinition, RequestDefinition},
        RunProfileId,
    },
    runner::{RunOptions, RunProfile},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};
#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn run_profiles_survive_turso_restart_and_validate_stale_references() {
    let executable =
        PathBuf::from(std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("storage worker"));
    let directory = std::env::temp_dir().join(format!("rustman-profiles-{}", RunProfileId::new()));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("test.db");
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let mut ws = DesktopWorkspace::create(Arc::new(owner.clone()), "Profiles".into())
        .await
        .unwrap();
    let workspace = ws.workspace_id();
    let collection = ws
        .create_collection(None, "Smoke".into())
        .await
        .unwrap()
        .value
        .id;
    let request = ws
        .create_definition(RequestDefinition::new(
            "HTTP",
            ProtocolDefinition::Http(HttpDefinition::default()),
        ))
        .await
        .unwrap();
    ws.save_request(request, Some(collection)).await.unwrap();
    let environment = ws
        .create_environment("Local".into())
        .await
        .unwrap()
        .value
        .id;
    let profile = RunProfile {
        fixtures: vec![],
        rules: vec![rustman_application::domain::runner_rules::RequestRules {
            request_id: request,
            rules: rustman_application::domain::runner_rules::StepRules {
                assertions: vec![
                    rustman_application::domain::runner_rules::Assertion::Status { code: 200 },
                ],
                extractors: vec![],
            },
        }],
        id: RunProfileId::new(),
        name: "Smoke".into(),
        collection,
        request_ids: vec![request],
        environment: Some(environment),
        options: RunOptions {
            iterations: 2,
            ..Default::default()
        },
    };
    ws.save_run_profile(profile.clone(), None, None)
        .await
        .unwrap();
    owner.close().await;
    drop(ws);
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let ws = DesktopWorkspace::load(workspace, Arc::new(owner.clone()))
        .await
        .unwrap();
    assert_eq!(
        ws.run_profiles().await.unwrap().profiles,
        vec![profile.clone()]
    );
    assert_eq!(
        ws.capture_profile(profile.id, None).await.unwrap().total(),
        2
    );
    ws.delete_environment(environment).await.unwrap();
    assert!(ws.capture_profile(profile.id, None).await.is_err());
    owner.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
