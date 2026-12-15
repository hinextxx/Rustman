//! Native catalogs use a disposable database and never open desktop workspace files.
use rustman_application::{
    catalog::{EnvironmentChange, WorkspaceCatalog},
    documents::StorageError,
    domain::{catalog::Member, EnvironmentEntryId, WorkspaceId},
    environment::DynamicValues,
    requests::RequestWorkspace,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};

fn dynamic() -> DynamicValues {
    DynamicValues {
        now: "fixed".into(),
        timestamp: "42".into(),
        uuid_v4: "v4".into(),
        uuid_v7: "v7".into(),
    }
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn native_catalogs_and_request_memberships_survive_owner_restarts() {
    let executable = PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
    );
    let id = WorkspaceId::new();
    let directory = std::env::temp_dir().join(format!("rustman-native-catalog-{id}"));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("native-test.db");
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let catalog = WorkspaceCatalog::new(Arc::new(owner.clone()));
    catalog
        .create_workspace(id, "Native workspace".into())
        .await
        .unwrap();
    let parent = catalog
        .create_collection(id, None, "APIs".into())
        .await
        .unwrap();
    let child = catalog
        .create_collection(id, Some(parent.value.id), "Development".into())
        .await
        .unwrap();
    let moved = catalog
        .move_collection(id, child.value.id, child.revision, None)
        .await
        .unwrap();
    let child = catalog
        .move_collection(id, child.value.id, moved.revision, Some(parent.value.id))
        .await
        .unwrap();
    let child = catalog
        .rename_collection(id, child.value.id, child.revision, "HTTP".into())
        .await
        .unwrap();

    let env = catalog
        .create_environment(id, "Local".into())
        .await
        .unwrap();
    let entry = EnvironmentEntryId::new();
    let env = catalog
        .change_environment(
            id,
            env.value.id,
            env.revision,
            EnvironmentChange::AddEntry {
                id: entry,
                key: "endpoint".into(),
                value: "http://localhost:12345".into(),
            },
        )
        .await
        .unwrap();
    let scope = catalog.workspace(id).await.unwrap();
    catalog
        .select_environment(id, scope.revision, Some(env.value.id))
        .await
        .unwrap();

    let requests = RequestWorkspace::new(id, Arc::new(owner.clone()));
    let mut editor = requests.new_request();
    let request = editor.capture().request_id();
    editor
        .acknowledge_save(
            requests
                .save_in_collection(&editor.capture(), Some(child.value.id))
                .await
                .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        catalog
            .delete_collection(id, child.value.id, child.revision)
            .await,
        Err(StorageError::InvalidInput(_))
    ));

    // Query more than one page through the real framed transport and SQL cursor.
    let mut expected = vec![parent.value.id.to_string()];
    for i in 0..4 {
        expected.push(
            catalog
                .create_collection(id, None, format!("Root {i}"))
                .await
                .unwrap()
                .value
                .id
                .to_string(),
        );
    }
    expected.sort();
    owner.close().await;
    drop((catalog, requests));

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let catalog = WorkspaceCatalog::new(Arc::new(owner.clone()));
    let requests = RequestWorkspace::new(id, Arc::new(owner.clone()));
    assert_eq!(
        catalog.list_workspaces(None, 1).await.unwrap().items[0]
            .value
            .id,
        id
    );
    assert_eq!(
        catalog
            .workspace(id)
            .await
            .unwrap()
            .value
            .selected_environment,
        Some(env.value.id)
    );
    assert_eq!(
        catalog.list_environments(id, None, 1).await.unwrap().items[0]
            .value
            .entries[0]
            .id,
        entry
    );
    assert_eq!(
        catalog
            .capture_environment(id, dynamic())
            .await
            .unwrap()
            .resolve("{{endpoint}}/{{TIMESTAMP}}"),
        Ok("http://localhost:12345/42".into())
    );
    assert_eq!(
        catalog
            .collection(id, child.value.id)
            .await
            .unwrap()
            .value
            .name,
        "HTTP"
    );
    assert_eq!(
        catalog.request_collection(id, request).await.unwrap(),
        Some(child.value.id)
    );
    assert_eq!(
        requests
            .load_saved(request)
            .await
            .unwrap()
            .unwrap()
            .definition,
        *editor.capture().definition()
    );
    let mut actual = Vec::new();
    let mut after = None;
    loop {
        let page = catalog.list_children(id, None, after, 2).await.unwrap();
        actual.extend(page.items.into_iter().map(|item| match item.value {
            Member::Collection { id } => id.to_string(),
            Member::Request { .. } => panic!("request must remain inside its collection"),
        }));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(actual, expected);

    let captured = catalog.capture_environment(id, dynamic()).await.unwrap();
    let updated = catalog
        .change_environment(
            id,
            env.value.id,
            env.revision,
            EnvironmentChange::SetValue {
                id: entry,
                value: "https://changed".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        catalog
            .change_environment(
                id,
                env.value.id,
                env.revision,
                EnvironmentChange::DeleteEntry { id: entry }
            )
            .await
            .unwrap_err(),
        StorageError::Conflict
    );
    assert_eq!(
        captured.resolve("{{endpoint}}"),
        Ok("http://localhost:12345".into())
    );
    catalog
        .delete_environment(id, env.value.id, updated.revision)
        .await
        .unwrap();
    editor
        .acknowledge_recovery(requests.autosave(&editor.capture()).await.unwrap())
        .unwrap();
    let saved = requests.load_saved(request).await.unwrap().unwrap();
    requests
        .delete_saved(request, saved.revision)
        .await
        .unwrap();
    assert!(matches!(
        requests.save(&editor.capture()).await,
        Err(StorageError::Conflict)
    ));
    catalog
        .delete_collection(id, child.value.id, child.revision)
        .await
        .unwrap();
    owner.close().await;
    drop((catalog, requests));

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let catalog = WorkspaceCatalog::new(Arc::new(owner.clone()));
    let requests = RequestWorkspace::new(id, Arc::new(owner.clone()));
    assert!(catalog
        .workspace(id)
        .await
        .unwrap()
        .value
        .selected_environment
        .is_none());
    assert!(catalog
        .list_environments(id, None, 1)
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(catalog
        .list_children(id, Some(parent.value.id), None, 1)
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        catalog.request_collection(id, request).await.unwrap_err(),
        StorageError::NotFound
    );
    assert!(requests.load_saved(request).await.unwrap().is_none());
    assert!(requests
        .restore_draft(editor.capture().draft_id())
        .await
        .unwrap()
        .unwrap()
        .is_dirty());
    owner.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
