use rustman_application::{
    documents::{DocumentKey, DocumentStore, StorageError},
    domain::{request::RequestDefinition, DraftId, RequestId},
    migration::{
        DraftMapping, InventoryManifest, ManifestRepository, MigrationPreview, SourceBundle,
        SourceCollection, SourceDocument, SourceWorkspace, SupplementalInventory,
    },
    records::RecordStore,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc};

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn migration_inventory_restarts_without_touching_sources_or_creating_native_entities() {
    let executable =
        PathBuf::from(std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("storage executable"));
    let directory =
        std::env::temp_dir().join(format!("rustman-migration-inventory-{}", RequestId::new()));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("workspace.db");
    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    for document in SourceDocument::ALL {
        owner
            .save(&document.key(), "{\"private-source\":true}")
            .await
            .unwrap();
    }
    let source = SourceBundle::capture(&owner).await.unwrap();
    let project = MigrationPreview::build(
        SourceWorkspace {
            name: "Private workspace".into(),
            collections: vec![SourceCollection {
                name: "Private collection".into(),
                requests: vec![Some(RequestDefinition::empty_http())],
            }],
            environments: Vec::new(),
            selected_environment: None,
            issues: Vec::new(),
        },
        Arc::from(source.get(SourceDocument::Project).unwrap()),
    )
    .unwrap();
    let manifest = InventoryManifest::new(
        &source,
        project.report().clone(),
        SupplementalInventory {
            drafts: vec![DraftMapping {
                request_id: RequestId::new(),
                draft_id: DraftId::new(),
                representable: false,
                websocket: true,
            }],
            ..Default::default()
        },
    )
    .unwrap();
    let repository = ManifestRepository::new(Arc::new(owner.clone()));
    let revision = repository.save(&manifest, None, &source).await.unwrap();
    source.verify(&owner).await.unwrap();
    assert!(RecordStore::read(
        &owner,
        &[DocumentKey::new(
            "native-workspaces",
            manifest.project.workspace_id.to_string()
        )
        .unwrap()]
    )
    .await
    .unwrap()[0]
        .is_none());
    owner.close().await;

    let owner = TursoStorageClient::connect(&executable, &database, StorageLimits::default())
        .await
        .unwrap();
    let repository = ManifestRepository::new(Arc::new(owner.clone()));
    let (loaded_revision, loaded) = repository.load(manifest.id).await.unwrap().unwrap();
    assert_eq!(loaded, manifest);
    assert_eq!(loaded_revision, revision);
    source.verify(&owner).await.unwrap();
    assert!(loaded.matches_source(&SourceBundle::capture(&owner).await.unwrap()));
    owner
        .save(&SourceDocument::Session.key(), "{\"private-source\":false}")
        .await
        .unwrap();
    let changed = SourceBundle::capture(&owner).await.unwrap();
    assert!(!loaded.matches_source(&changed));
    assert_eq!(
        repository.save(&loaded, Some(revision), &changed).await,
        Err(StorageError::Conflict)
    );
    assert_eq!(
        repository.load(loaded.id).await.unwrap(),
        Some((revision, loaded))
    );
    owner.close().await;
    std::fs::remove_dir_all(directory).unwrap();
}
