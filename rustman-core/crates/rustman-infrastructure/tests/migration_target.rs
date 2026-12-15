use rustman_application::{
    documents::{DocumentKey, StorageError},
    domain::MigrationId,
    migration::{
        BackupRepository, ConversionPlan, ConversionTargetCoordinator, DesktopLayout,
        FreshTargetFactory, InventoryManifest, LegacyDesktopMetadata, MigrationPreview,
        SourceBundle, SourceWorkspace, SupplementalInventory, TargetMutationSet,
    },
    records::RecordMutation,
};
use rustman_infrastructure::{migration::TursoFreshTargetFactory, storage::StorageLimits};
use std::path::PathBuf;

fn executable() -> PathBuf {
    PathBuf::from(
        std::env::var_os("RUSTMAN_STORAGED_TEST_BIN")
            .expect("RUSTMAN_STORAGED_TEST_BIN must point to rustman-storaged"),
    )
    .canonicalize()
    .unwrap()
}

fn empty_candidate(source: &SourceBundle) -> (InventoryManifest, ConversionPlan) {
    let preview = MigrationPreview::build(
        SourceWorkspace {
            name: "Imported workspace".into(),
            collections: Vec::new(),
            environments: Vec::new(),
            selected_environment: None,
            issues: Vec::new(),
        },
        std::sync::Arc::from("exact source"),
    )
    .unwrap();
    let manifest = InventoryManifest::new(
        source,
        preview.report().clone(),
        SupplementalInventory::default(),
    )
    .unwrap();
    let plan = ConversionPlan::new(
        &manifest,
        "Imported workspace".into(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        DesktopLayout::default(),
        LegacyDesktopMetadata::default(),
    );
    (manifest, plan)
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn create_new_target_rejects_collisions_and_discards_only_its_owned_directory() {
    let root = std::env::temp_dir().join(format!("rustman-target-factory-{}", MigrationId::new()));
    std::fs::create_dir(&root).unwrap();
    let factory =
        TursoFreshTargetFactory::new(executable(), root.clone(), StorageLimits::default()).unwrap();
    let migration = MigrationId::new();
    let target = factory.create_new(migration).await.unwrap();
    target
        .records()
        .commit(&[RecordMutation {
            key: DocumentKey::new("proof", "record").unwrap(),
            expected_revision: None,
            value: Some("durable".into()),
        }])
        .await
        .unwrap();
    let directory = root.join(format!("native-{migration}"));
    assert!(directory.join("rustman.db").exists());
    target.discard().await.unwrap();
    assert!(!directory.exists());

    let collision = MigrationId::new();
    let occupied = root.join(format!("native-{collision}"));
    std::fs::create_dir(&occupied).unwrap();
    std::fs::write(occupied.join("unrelated"), b"preserve").unwrap();
    assert!(matches!(
        factory.create_new(collision).await,
        Err(StorageError::Conflict)
    ));
    assert_eq!(
        std::fs::read(occupied.join("unrelated")).unwrap(),
        b"preserve"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn sealed_backup_converts_to_a_validated_dormant_target_without_activation() {
    let base = std::env::temp_dir().join(format!("rustman-conversion-{}", MigrationId::new()));
    let backup_root = base.join("backups");
    let target_root = base.join("targets");
    std::fs::create_dir_all(&backup_root).unwrap();
    std::fs::create_dir(&target_root).unwrap();
    let executable = executable();
    let limits = StorageLimits::default();
    let source = SourceBundle::new([Some("exact source".into()), None, None, None]).unwrap();
    let (manifest, plan) = empty_candidate(&source);

    let backup_factory =
        TursoFreshTargetFactory::new(executable.clone(), backup_root.clone(), limits).unwrap();
    let backup_store = backup_factory.create_new(manifest.id).await.unwrap();
    let backups = BackupRepository::new(backup_store.records());
    backups.seal(manifest.id, &source).await.unwrap();
    let backup_retained = backup_store.retain().await.unwrap();
    let backup_store = backup_factory.reopen(&backup_retained).await.unwrap();
    let backup = BackupRepository::new(backup_store.records())
        .restore(manifest.id)
        .await
        .unwrap()
        .unwrap();
    let mutations = TargetMutationSet::build(&manifest, &plan, &backup).unwrap();

    let target_factory = std::sync::Arc::new(
        TursoFreshTargetFactory::new(executable, target_root.clone(), limits).unwrap(),
    );
    let coordinator = ConversionTargetCoordinator::new(target_factory);
    let prepared = coordinator.prepare(&mutations).await.unwrap();
    assert_eq!(prepared.receipt().records, 2);
    assert!(format!("{prepared:?}").contains("PreparedTarget"));
    let target_retained = prepared.retain().await.unwrap();
    let reopened = coordinator
        .reopen(&target_retained, &mutations)
        .await
        .unwrap();
    assert_eq!(reopened.receipt(), &target_retained.target);
    reopened.discard().await.unwrap();
    backup_store.discard().await.unwrap();
    assert!(std::fs::read_dir(backup_root).unwrap().next().is_none());
    assert!(std::fs::read_dir(target_root).unwrap().next().is_none());
    std::fs::remove_dir_all(base).unwrap();
}
