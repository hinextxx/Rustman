//! Restore acceptance uses disposable directories and separately owned Turso processes.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::{ExecutionId, StorageReservationId},
    installation::NativeInstallationRepository,
    workspace_backup::{
        restore_workspace, ArchiveInspection, ArchivePolicy, CaptureOptions, RestoreTargetFactory,
        WorkspaceCapture,
    },
};
use rustman_infrastructure::{
    storage::{StorageLimits, TursoStorageClient},
    workspace_restore::TursoRestoreFactory,
};
use std::{path::PathBuf, sync::Arc};

struct Fixture {
    executable: PathBuf,
    directory: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let executable = PathBuf::from(
            std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("set RUSTMAN_STORAGED_TEST_BIN"),
        );
        let directory =
            std::env::temp_dir().join(format!("rustman-restore-{}", ExecutionId::new()));
        std::fs::create_dir(&directory).unwrap();
        Self {
            executable,
            directory,
        }
    }
    fn factory(&self) -> TursoRestoreFactory {
        TursoRestoreFactory::new(
            self.executable.clone(),
            self.directory.clone(),
            StorageLimits::default(),
        )
        .unwrap()
    }
    fn target(&self, id: StorageReservationId) -> PathBuf {
        self.directory.join(format!("restore-{id}"))
    }
    async fn open(&self, directory: &std::path::Path) -> Result<TursoStorageClient, StorageError> {
        TursoStorageClient::connect_existing(
            &self.executable,
            &directory.join("rustman.db"),
            StorageLimits::default(),
        )
        .await
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_restore_preserves_recovery_versions_and_source_across_real_owner_restart() {
    let fixture = Fixture::new();
    let source_dir = fixture.directory.join("source");
    std::fs::create_dir(&source_dir).unwrap();
    let source = TursoStorageClient::create_new(
        &fixture.executable,
        &source_dir.join("rustman.db"),
        StorageLimits::default(),
    )
    .await
    .unwrap();
    let mut desktop = DesktopWorkspace::create(Arc::new(source.clone()), "Source".into())
        .await
        .unwrap();
    let workspace = desktop.workspace_id();
    let installation = NativeInstallationRepository::new(Arc::new(source.clone()));
    let source_root = installation.create(workspace).await.unwrap();
    let collection = desktop
        .create_collection(None, "HTTP".into())
        .await
        .unwrap()
        .value
        .id;
    let request = desktop.create_http_request().await.unwrap();
    desktop
        .save_request(request, Some(collection))
        .await
        .unwrap();
    let opened = desktop.opened_request(request).unwrap();
    let mut definition = opened.definition;
    definition.name = "Saved version two".into();
    desktop
        .edit_request(request, opened.edit_revision, definition)
        .await
        .unwrap();
    let saved = desktop
        .save_request(request, Some(collection))
        .await
        .unwrap();
    assert_eq!(saved.value(), 2);
    let opened = desktop.opened_request(request).unwrap();
    let mut definition = opened.definition;
    definition.name = "Unsaved recovery".into();
    desktop
        .edit_request(request, opened.edit_revision, definition)
        .await
        .unwrap();
    let expected_editor = desktop.opened_request(request).unwrap();
    let env = desktop
        .create_environment("Private".into())
        .await
        .unwrap()
        .value
        .id;
    desktop
        .add_environment_entry(env, "token".into(), "restore-private-marker".into())
        .await
        .unwrap();
    desktop.select_environment(Some(env)).await.unwrap();
    let options = CaptureOptions {
        recovery: true,
        ..Default::default()
    };
    let capture = WorkspaceCapture::capture(Arc::new(source.clone()), workspace, options, None)
        .await
        .unwrap();
    let original = capture.encode_archive(ArchivePolicy::Plaintext).unwrap();

    for policy in [ArchivePolicy::Plaintext, ArchivePolicy::Portable] {
        let encoded = capture.encode_archive(policy).unwrap();
        let archive = ArchiveInspection::parse(&encoded, None).await.unwrap();
        let factory = fixture.factory();
        let receipt = restore_workspace(archive, &factory, None).await.unwrap();
        let destination = factory.directory(&receipt);
        assert_ne!(source_dir, destination);
        assert!(!destination.join(".rustman-restore-pending").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&destination)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
        let restored = fixture.open(&destination).await.unwrap();
        let selected = rustman_application::startup::NativeWorkspaceStore::open_existing(
            Arc::new(restored.clone()),
        )
        .await
        .unwrap();
        assert_eq!(selected.workspace_id(), workspace);
        selected.close().await.unwrap();
        let restored_root = NativeInstallationRepository::new(Arc::new(restored.clone()))
            .load()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(restored_root.value.workspace_id, workspace);
        assert_eq!(restored_root.revision.value(), 1);
        let actual = WorkspaceCapture::capture(
            Arc::new(restored.clone()),
            workspace,
            receipt.options(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(actual.encode_archive(policy).unwrap(), encoded);
        let mut loaded = DesktopWorkspace::load(workspace, Arc::new(restored.clone()))
            .await
            .unwrap();
        if policy == ArchivePolicy::Plaintext {
            assert_eq!(loaded.opened_request(request).unwrap(), expected_editor);
            // A reset-to-one import would conflict with the preserved recovery base here.
            assert_eq!(
                loaded
                    .save_request(request, Some(collection))
                    .await
                    .unwrap()
                    .value(),
                3
            );
        } else {
            assert!(!encoded.contains("restore-private-marker"));
            assert_eq!(receipt.summary().recovery_drafts, 0);
            assert!(loaded.opened_request(request).is_err());
        }
        drop(loaded);
        restored.close().await;
    }
    assert_eq!(installation.load().await.unwrap().unwrap(), source_root);
    assert_eq!(desktop.opened_request(request).unwrap(), expected_editor);
    let source_after =
        WorkspaceCapture::capture(Arc::new(source.clone()), workspace, options, None)
            .await
            .unwrap();
    assert_eq!(
        source_after
            .encode_archive(ArchivePolicy::Plaintext)
            .unwrap(),
        original
    );
    drop(desktop);
    source.close().await;
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_restore_pending_cancel_collision_and_marker_tampering_fail_closed() {
    let fixture = Fixture::new();
    let factory = fixture.factory();
    let id = StorageReservationId::new();
    let target = factory.create_new(id).await.unwrap();
    let path = fixture.target(id);
    let marker = path.join(".rustman-restore-pending");
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), id.to_string());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&marker).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(matches!(
        fixture.open(&path).await,
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        factory.create_new(id).await,
        Err(StorageError::Conflict)
    ));
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), id.to_string());
    target.discard().await.unwrap();
    assert!(!path.exists());

    // Dropped/canceled targets remain visibly pending, not ready to open.
    let id = StorageReservationId::new();
    let target = factory.create_new(id).await.unwrap();
    drop(target);
    let path = fixture.target(id);
    assert!(matches!(
        fixture.open(&path).await,
        Err(StorageError::InvalidInput(_))
    ));
    assert!(path.join(".rustman-restore-pending").is_file());

    let id = StorageReservationId::new();
    let mut target = factory.create_new(id).await.unwrap();
    let path = fixture.target(id);
    std::fs::write(path.join(".rustman-restore-pending"), "foreign-reservation").unwrap();
    std::fs::write(path.join("sentinel"), "must survive").unwrap();
    assert!(target.reopen().await.is_err());
    assert!(target.discard().await.is_err());
    assert_eq!(
        std::fs::read_to_string(path.join("sentinel")).unwrap(),
        "must survive"
    );
    assert!(matches!(
        fixture.open(&path).await,
        Err(StorageError::InvalidInput(_))
    ));
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_restore_never_cleans_up_a_symlinked_marker_or_target() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let factory = fixture.factory();
    for replace_directory in [false, true] {
        let id = StorageReservationId::new();
        let mut target = factory.create_new(id).await.unwrap();
        let path = fixture.target(id);
        let foreign = fixture.directory.join(format!("foreign-{id}"));
        std::fs::create_dir(&foreign).unwrap();
        std::fs::write(foreign.join("sentinel"), "must survive").unwrap();
        if replace_directory {
            std::fs::rename(&path, fixture.directory.join(format!("moved-{id}"))).unwrap();
            symlink(&foreign, &path).unwrap();
        } else {
            let marker = path.join(".rustman-restore-pending");
            std::fs::remove_file(&marker).unwrap();
            std::fs::write(foreign.join("marker"), id.to_string()).unwrap();
            symlink(foreign.join("marker"), marker).unwrap();
        }
        assert!(target.reopen().await.is_err());
        assert!(target.discard().await.is_err());
        assert_eq!(
            std::fs::read_to_string(foreign.join("sentinel")).unwrap(),
            "must survive"
        );
    }
}
