//! Runs the headless use cases against the real, separately built Turso owner.
use rustman_application::{
    catalog::WorkspaceCatalog,
    documents::StorageError,
    domain::{
        request::{ProtocolDefinition, RequestDefinition},
        WorkspaceId,
    },
    requests::{RequestEditor, RequestWorkspace},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};

fn edit(editor: &mut RequestEditor, url: &str) {
    let captured = editor.capture();
    let mut definition = captured.definition().clone();
    let ProtocolDefinition::Http(http) = &mut definition.protocol else {
        panic!("expected HTTP");
    };
    http.url = url.into();
    editor
        .replace(captured.edit_revision(), definition)
        .unwrap();
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn native_requests_preserve_saved_revisions_and_recovery_across_process_restarts() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let workspace_id = WorkspaceId::new();
    let directory = std::env::temp_dir().join(format!("rustman-native-requests-{workspace_id}"));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("native-test.db");
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    WorkspaceCatalog::new(Arc::new(owner.clone()))
        .create_workspace(workspace_id, "Native test".into())
        .await
        .unwrap();
    let workspace = RequestWorkspace::new(workspace_id, Arc::new(owner.clone()));
    let mut editor = workspace.new_request();
    edit(&mut editor, "{{endpoint}}/first");
    let request_id = editor.capture().request_id();
    let draft_id = editor.capture().draft_id();
    editor
        .acknowledge_recovery(workspace.autosave(&editor.capture()).await.unwrap())
        .unwrap();
    assert!(workspace.load_saved(request_id).await.unwrap().is_none());
    owner.close().await;
    drop(workspace);

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let workspace = RequestWorkspace::new(workspace_id, Arc::new(owner.clone()));
    let mut editor = workspace.restore_draft(draft_id).await.unwrap().unwrap();
    let captured = editor.capture();
    assert!(editor.is_dirty());
    editor
        .acknowledge_save(workspace.save(&captured).await.unwrap())
        .unwrap();
    let saved = workspace.load_saved(request_id).await.unwrap().unwrap();
    assert_eq!(saved.revision.value(), 1);
    assert_eq!(saved.definition, *captured.definition());
    assert!(!editor.is_dirty());
    assert!(workspace.restore_draft(draft_id).await.unwrap().is_none());
    // Replaying an uncertain Save cannot increment a revision or repeat the write.
    assert!(matches!(
        workspace.save(&captured).await,
        Err(StorageError::Conflict)
    ));
    assert_eq!(
        workspace.load_saved(request_id).await.unwrap().unwrap(),
        saved
    );

    let mut stale_editor = workspace.open_saved(request_id).await.unwrap().unwrap();
    edit(&mut editor, "newer saved definition");
    editor
        .acknowledge_save(workspace.save(&editor.capture()).await.unwrap())
        .unwrap();
    edit(&mut stale_editor, "recoverable conflicting editor");
    stale_editor
        .acknowledge_recovery(workspace.autosave(&stale_editor.capture()).await.unwrap())
        .unwrap();
    assert!(matches!(
        workspace.save(&stale_editor.capture()).await,
        Err(StorageError::Conflict)
    ));
    let conflicting_draft = stale_editor.capture().draft_id();
    let committed = workspace.load_saved(request_id).await.unwrap().unwrap();
    assert_eq!(committed.revision.value(), 2);
    assert_eq!(committed.definition, *editor.capture().definition());
    // A fresh draft with a reused name still receives an unrelated stable identity.
    let fresh = RequestEditor::new(workspace_id, RequestDefinition::empty_http());
    assert_ne!(fresh.capture().request_id(), request_id);
    owner.close().await;
    drop(workspace);

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let workspace = RequestWorkspace::new(workspace_id, Arc::new(owner.clone()));
    assert_eq!(
        workspace.load_saved(request_id).await.unwrap().unwrap(),
        committed
    );
    let recovered = workspace
        .restore_draft(conflicting_draft)
        .await
        .unwrap()
        .unwrap();
    assert!(recovered.is_dirty());
    assert_eq!(
        recovered.capture().definition(),
        stale_editor.capture().definition()
    );
    assert!(matches!(
        workspace.save(&recovered.capture()).await,
        Err(StorageError::Conflict)
    ));
    owner.close().await;
    assert!(matches!(
        workspace.save(&editor.capture()).await,
        Err(StorageError::Unavailable)
    ));
    std::fs::remove_dir_all(directory).unwrap();
}
