use rustman_application::{
    catalog::WorkspaceCatalog,
    domain::{
        request::{ProtocolDefinition, WebSocketPayload},
        WorkspaceId,
    },
    requests::RequestWorkspace,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn native_websocket_binary_draft_and_saved_definition_survive_restarts() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let id = WorkspaceId::new();
    let directory = std::env::temp_dir().join(format!("rustman-native-websocket-{id}"));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("test.db");
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    WorkspaceCatalog::new(Arc::new(owner.clone()))
        .create_workspace(id, "WebSockets".into())
        .await
        .unwrap();
    let repository = RequestWorkspace::new(id, Arc::new(owner.clone()));
    let mut editor = repository.new_websocket_request();
    let captured = editor.capture();
    let mut definition = captured.definition().clone();
    let ProtocolDefinition::Websocket(ws) = &mut definition.protocol else {
        unreachable!()
    };
    ws.url = "wss://{{endpoint}}".into();
    ws.subprotocols = vec!["one".into(), "two".into()];
    ws.payload = WebSocketPayload::Binary {
        bytes: vec![0, 128, 255],
    };
    editor
        .replace(captured.edit_revision(), definition.clone())
        .unwrap();
    repository.autosave(&editor.capture()).await.unwrap();
    owner.close().await;

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let repository = RequestWorkspace::new(id, Arc::new(owner.clone()));
    let mut editor = repository
        .restore_draft(captured.draft_id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(editor.capture().definition(), &definition);
    editor
        .acknowledge_save(repository.save(&editor.capture()).await.unwrap())
        .unwrap();
    assert!(!editor.is_dirty());
    owner.close().await;

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let repository = RequestWorkspace::new(id, Arc::new(owner.clone()));
    assert_eq!(
        repository
            .open_saved(captured.request_id())
            .await
            .unwrap()
            .unwrap()
            .capture()
            .definition(),
        &definition
    );
    assert!(repository
        .restore_draft(captured.draft_id())
        .await
        .unwrap()
        .is_none());
    owner.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
