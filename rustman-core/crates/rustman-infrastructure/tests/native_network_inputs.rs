//! Saved input and archive persistence do not invoke any network adapter or script runner.
use rustman_application::{
    catalog::WorkspaceCatalog,
    documents::StorageError,
    domain::{
        history::{HistoryEntry, HistoryOrigin},
        request::*,
        ExecutionId, MigrationId, WorkspaceId,
    },
    history::HistoryRepository,
    requests::RequestWorkspace,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn native_network_inputs_and_history_survive_turso_restart() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let workspace_id = WorkspaceId::new();
    let directory = std::env::temp_dir().join(format!("rustman-native-inputs-{workspace_id}"));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("test.db");
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let store = Arc::new(owner.clone());
    WorkspaceCatalog::new(store.clone())
        .create_workspace(workspace_id, "Native test".into())
        .await
        .unwrap();
    let workspace = RequestWorkspace::new(workspace_id, store.clone());
    let mut expected = Vec::new();
    for protocol in [
        ProtocolDefinition::Graphql(GraphqlDefinition { connection_init: String::new(), security: Default::default(),
            operation_timeout_ms: 30_000,
            query: "query { incomplete".into(),
            auth: HeaderAuthorization {
                password: SecretInput::Unavailable,
                ..Default::default()
            },
            ..Default::default()
        }),
        ProtocolDefinition::Sse(SseDefinition {
            url: "{{endpoint}}".into(),
            event_type: "events".into(),
            options: Default::default(),
        }),
        ProtocolDefinition::SocketIo(SocketIoDefinition {
            message: "{raw".into(),
            auth_token: SecretInput::Unavailable,
            ..Default::default()
        }),
        ProtocolDefinition::Mqtt(MqttDefinition {
            keep_alive: "{{seconds}}".into(),
            password: SecretInput::Unavailable,
            subscriptions: vec![MqttSubscriptionInput {
                topic: "events/#".into(),
                qos: MqttQos::ExactlyOnce,
            }],
            ..Default::default()
        }),
    ] {
        let mut definition = RequestDefinition::new("Network editor", protocol);
        definition.variables.push(InputRow {
            enabled: false,
            key: "secret".into(),
            value: "{{input}}".into(),
        });
        let mut editor = workspace.new_definition(definition);
        editor
            .acknowledge_recovery(workspace.autosave(&editor.capture()).await.unwrap())
            .unwrap();
        expected.push(editor.capture());
    }
    let history = HistoryRepository::new(workspace_id, store);
    let entry = HistoryEntry {
        id: ExecutionId::new(),
        workspace_id,
        created_at_ms: 1,
        starred: true,
        request: RequestDefinition::empty_http(),
        status_text: Some("200 OK".into()),
        duration_text: Some("0.003 s".into()),
        origin: HistoryOrigin::Imported {
            migration_id: MigrationId::new(),
            source_id: ExecutionId::new(),
            source_index: 51,
        },
    };
    let original_revision = history.insert(&entry).await.unwrap();
    owner.close().await;

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let store = Arc::new(owner.clone());
    let workspace = RequestWorkspace::new(workspace_id, store.clone());
    for captured in &expected {
        let mut recovered = workspace
            .restore_draft(captured.draft_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(recovered.capture().definition(), captured.definition());
        recovered
            .acknowledge_save(workspace.save(&recovered.capture()).await.unwrap())
            .unwrap();
        assert!(workspace
            .restore_draft(captured.draft_id())
            .await
            .unwrap()
            .is_none());
    }
    let history = HistoryRepository::new(workspace_id, store);
    assert_eq!(history.get(entry.id).await.unwrap().unwrap().value, entry);
    let next = history
        .set_starred(entry.id, original_revision, false)
        .await
        .unwrap();
    assert!(matches!(
        history.delete(entry.id, original_revision).await,
        Err(StorageError::Conflict)
    ));
    owner.close().await;

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let store = Arc::new(owner.clone());
    let workspace = RequestWorkspace::new(workspace_id, store.clone());
    for captured in &expected {
        assert_eq!(
            workspace
                .load_saved(captured.request_id())
                .await
                .unwrap()
                .unwrap()
                .definition,
            *captured.definition()
        );
    }
    let history = HistoryRepository::new(workspace_id, store);
    assert!(!history.get(entry.id).await.unwrap().unwrap().value.starred);
    history.delete(entry.id, next).await.unwrap();
    assert!(matches!(
        history.insert(&entry).await,
        Err(StorageError::Conflict)
    ));
    owner.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
