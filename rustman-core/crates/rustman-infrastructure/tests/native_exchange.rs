//! Native exchange against the production Turso worker, including a late conflict.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::{DocumentKey, StorageError},
    domain::{request::*, WorkspaceId},
    exchange::{ConflictPolicy, CredentialPolicy, MAX_EXCHANGE_MUTATIONS},
    records::{RecordMutation, RecordStore},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};

#[test]
fn native_exchange_application_and_worker_transaction_limits_match() {
    assert_eq!(
        MAX_EXCHANGE_MUTATIONS,
        rustman_storage_api::records::MAX_MUTATIONS
    );
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn native_exchange_all_protocols_survive_turso_restart_and_late_conflicts_roll_back() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let directory =
        std::env::temp_dir().join(format!("rustman-native-exchange-{}", WorkspaceId::new()));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("test.db");
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let workspace = DesktopWorkspace::create(Arc::new(owner.clone()), "Exchange test".into())
        .await
        .unwrap();
    let id = workspace.workspace_id();
    let protocols = [
        ProtocolDefinition::Http(HttpDefinition::default()),
        RequestDefinition::empty_websocket().protocol,
        ProtocolDefinition::Graphql(GraphqlDefinition::default()),
        ProtocolDefinition::Sse(SseDefinition::default()),
        ProtocolDefinition::SocketIo(SocketIoDefinition::default()),
        ProtocolDefinition::Mqtt(MqttDefinition::default()),
        ProtocolDefinition::Tcp(SocketDraft::default()),
        ProtocolDefinition::Udp(SocketDraft::default()),
    ];
    let requests: Vec<_> = (0..80).map(|index| serde_json::json!({
        "collection": 1,
        "definition": RequestDefinition { name: format!("Request {index:02}"), protocol: protocols[index % 8].clone(), variables: vec![] }
    })).collect();
    let input = serde_json::json!({"format":"rustman-collections", "version":1, "credentials_included":true,
        "collections":[{"id":1,"parent":null,"name":"Network"}], "requests":requests,
        "environments":[{"name":"Local","entries":[{"key":"base","value":"http://localhost","enabled":true}]}]
    }).to_string();
    let plan = workspace
        .preview_collection_import(&input, ConflictPolicy::Reject)
        .await
        .unwrap();
    workspace.import_collections(plan).await.unwrap();
    let exported = workspace
        .export_collections(CredentialPolicy::Include)
        .await
        .unwrap();
    owner.close().await;
    drop(workspace);
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let workspace = DesktopWorkspace::load(id, Arc::new(owner.clone()))
        .await
        .unwrap();
    assert_eq!(
        workspace
            .export_collections(CredentialPolicy::Include)
            .await
            .unwrap(),
        exported
    );
    let target = DesktopWorkspace::create(Arc::new(owner.clone()), "Fresh target".into())
        .await
        .unwrap();
    let plan = target
        .preview_collection_import(&exported, ConflictPolicy::Reject)
        .await
        .unwrap();
    target.import_collections(plan).await.unwrap();
    let projection = target.projection().await.unwrap();
    assert_eq!(projection.workspace.requests.len(), 80);
    assert_eq!(
        projection.workspace.environments[0].value.entries[0].value,
        "http://localhost"
    );
    let original = workspace.projection().await.unwrap();
    let mut expected: Vec<_> = original
        .workspace
        .requests
        .iter()
        .map(|r| &r.saved.definition)
        .collect();
    let mut actual: Vec<_> = projection
        .workspace
        .requests
        .iter()
        .map(|r| &r.saved.definition)
        .collect();
    expected.sort_by_key(|r| &r.name);
    actual.sort_by_key(|r| &r.name);
    assert_eq!(expected, actual);

    let first = DocumentKey::new("exchange-rollback-test", "0").unwrap();
    let mut mutations: Vec<_> = (0..70)
        .map(|index| RecordMutation {
            key: DocumentKey::new("exchange-rollback-test", index.to_string()).unwrap(),
            expected_revision: None,
            value: Some("{}".into()),
        })
        .collect();
    mutations.push(RecordMutation {
        key: DocumentKey::new("native-workspaces", id.to_string()).unwrap(),
        expected_revision: None,
        value: Some("{}".into()),
    });
    assert!(matches!(
        owner.commit(&mutations).await,
        Err(StorageError::Conflict)
    ));
    assert!(owner.read(&[first]).await.unwrap()[0].is_none());
    owner.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
