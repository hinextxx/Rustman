//! Candidate opening keeps the current process owner alive and never seeds a workspace.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{ExecutionId, WorkspaceId},
    installation::NativeInstallationRepository,
    startup::NativeWorkspaceStore,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_infrastructure::workspace_open::ExistingWorkspaceCandidate;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

struct Fixture {
    executable: PathBuf,
    directory: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let executable = std::env::var_os("RUSTMAN_STORAGED_TEST_BIN")
            .expect("storage worker")
            .into();
        let directory =
            std::env::temp_dir().join(format!("rustman-workspace-open-{}", ExecutionId::new()));
        std::fs::create_dir(&directory).unwrap();
        Self {
            executable,
            directory,
        }
    }
    async fn create(&self, name: &str) -> (PathBuf, TursoStorageClient, WorkspaceId) {
        let directory = self.directory.join(name);
        std::fs::create_dir(&directory).unwrap();
        let database = directory.join("rustman.db");
        let client =
            TursoStorageClient::create_new(&self.executable, &database, StorageLimits::default())
                .await
                .unwrap();
        let id = WorkspaceId::new();
        NativeInstallationRepository::new(Arc::new(client.clone()))
            .create_workspace(id, name.into())
            .await
            .unwrap();
        (database, client, id)
    }
    async fn open(
        &self,
        path: &Path,
    ) -> Result<TursoStorageClient, rustman_application::documents::StorageError> {
        TursoStorageClient::connect_existing(&self.executable, path, StorageLimits::default()).await
    }

    async fn prepare(
        &self,
        database: &Path,
    ) -> Result<ExistingWorkspaceCandidate, rustman_application::documents::StorageError> {
        ExistingWorkspaceCandidate::prepare(
            &self.executable,
            database.parent().unwrap(),
            Some(&self.directory),
            StorageLimits::default(),
            None,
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
async fn workspace_candidate_rejects_stale_receipts_for_the_same_directory_and_identity() {
    use rustman_application::{
        documents::StorageError, records::RecordRevision,
        workspace_selection::VersionedWorkspaceSelection,
    };
    let fixture = Fixture::new();
    let (path, owner, _) = fixture.create("candidate").await;
    owner.close().await;
    let first = fixture.prepare(&path).await.unwrap();
    let stale = VersionedWorkspaceSelection {
        revision: RecordRevision::try_from(1).unwrap(),
        value: first.selection().clone(),
    };
    first.cancel().await;
    let second = fixture.prepare(&path).await.unwrap();
    assert_eq!(second.selection().directory, stale.value.directory);
    assert_eq!(second.selection().workspace_id, stale.value.workspace_id);
    assert_ne!(second.selection().command_id, stale.value.command_id);
    assert!(matches!(
        second.activate(&stale).await,
        Err(StorageError::Conflict)
    ));
    let fresh = fixture.prepare(&path).await.unwrap();
    let receipt = VersionedWorkspaceSelection {
        revision: RecordRevision::try_from(2).unwrap(),
        value: fresh.selection().clone(),
    };
    let selected = fresh.activate(&receipt).await.unwrap();
    selected.close().await;
    fixture.open(&path).await.unwrap().close().await;
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_create_new_is_private_unique_empty_and_never_activates_or_deletes() {
    let fixture = Fixture::new();
    let (_, source, source_id) = fixture.create("active").await;
    let original = NativeInstallationRepository::new(Arc::new(source.clone()))
        .load()
        .await
        .unwrap();
    let first = ExistingWorkspaceCandidate::create_new(
        &fixture.executable,
        &fixture.directory,
        "New workspace".into(),
        Some(&fixture.directory),
        StorageLimits::default(),
    )
    .await
    .unwrap();
    let directory = first.directory().to_path_buf();
    let id = first.inspection().workspace_id;
    assert_ne!(id, source_id);
    assert_eq!(
        (
            first.inspection().requests,
            first.inspection().open_tabs,
            first.inspection().host_records
        ),
        (0, 0, 0)
    );
    assert!(!directory.join(".rustman-workspace-pending").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    assert!(fixture.open(&directory.join("rustman.db")).await.is_err());
    first.cancel().await;
    assert!(
        directory.join("rustman.db").exists(),
        "Cancel never deletes a created workspace"
    );
    let reopened = fixture
        .prepare(&directory.join("rustman.db"))
        .await
        .unwrap();
    assert_eq!(reopened.inspection().workspace_id, id);
    reopened.cancel().await;
    let second = ExistingWorkspaceCandidate::create_new(
        &fixture.executable,
        &fixture.directory,
        "New workspace".into(),
        Some(&fixture.directory),
        StorageLimits::default(),
    )
    .await
    .unwrap();
    assert_ne!(second.directory(), directory);
    assert_ne!(second.inspection().workspace_id, id);
    second.cancel().await;
    assert_eq!(
        NativeInstallationRepository::new(Arc::new(source.clone()))
            .load()
            .await
            .unwrap(),
        original
    );
    source.close().await;
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_create_rejects_bad_name_or_isolation_before_reserving_and_blocks_pending_open() {
    let fixture = Fixture::new();
    let allowed = fixture.directory.join("allowed");
    std::fs::create_dir(&allowed).unwrap();
    for (parent, name) in [(&allowed, " "), (&fixture.directory, "Outside")] {
        assert!(ExistingWorkspaceCandidate::create_new(
            &fixture.executable,
            parent,
            name.into(),
            Some(&allowed),
            StorageLimits::default()
        )
        .await
        .is_err());
    }
    assert_eq!(std::fs::read_dir(&fixture.directory).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&allowed).unwrap().count(), 0);
    let (path, owner, _) = fixture.create("pending").await;
    owner.close().await;
    std::fs::write(
        path.parent().unwrap().join(".rustman-workspace-pending"),
        "incomplete create",
    )
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(fixture.prepare(&path).await.is_err());
    assert!(
        TursoStorageClient::connect(&fixture.executable, &path, StorageLimits::default())
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn existing_workspace_open_failure_and_cancel_preserve_the_current_owner() {
    let fixture = Fixture::new();
    let (source_path, source, source_id) = fixture.create("source").await;
    let root = NativeInstallationRepository::new(Arc::new(source.clone()));
    let before = root.load().await.unwrap();
    let missing = fixture.directory.join("missing/rustman.db");
    assert!(fixture.open(&missing).await.is_err());
    assert!(!missing.parent().unwrap().exists());
    assert!(
        fixture.open(&source_path).await.is_err(),
        "the current owner must not be stolen"
    );
    assert_eq!(root.load().await.unwrap(), before);

    let (candidate_path, candidate, candidate_id) = fixture.create("candidate").await;
    assert_ne!(candidate_id, source_id);
    candidate.close().await;
    let marker = candidate_path
        .parent()
        .unwrap()
        .join(".rustman-restore-pending");
    std::fs::write(&marker, b"pending test target").unwrap();
    assert!(fixture.open(&candidate_path).await.is_err());
    assert_eq!(root.load().await.unwrap(), before);
    std::fs::remove_file(marker).unwrap();

    let candidate = fixture.open(&candidate_path).await.unwrap();
    let selected = NativeWorkspaceStore::open_existing(Arc::new(candidate.clone()))
        .await
        .unwrap();
    assert_eq!(selected.workspace_id(), candidate_id);
    selected.close().await.unwrap();
    candidate.close().await;
    // Canceling this candidate only closes its owner; source writes still succeed.
    let current = DesktopWorkspace::load(source_id, Arc::new(source.clone()))
        .await
        .unwrap();
    current
        .create_collection(None, "Current remains writable".into())
        .await
        .unwrap();
    assert_eq!(root.load().await.unwrap(), before);
    drop(current);
    source.close().await;

    let source = fixture.open(&source_path).await.unwrap();
    let current = DesktopWorkspace::load(source_id, Arc::new(source.clone()))
        .await
        .unwrap();
    assert_eq!(
        current
            .projection()
            .await
            .unwrap()
            .workspace
            .collections
            .len(),
        1
    );
    let candidate = fixture.open(&candidate_path).await.unwrap();
    let other = DesktopWorkspace::load(candidate_id, Arc::new(candidate.clone()))
        .await
        .unwrap();
    assert!(other
        .projection()
        .await
        .unwrap()
        .workspace
        .collections
        .is_empty());
    drop(current);
    drop(other);
    source.close().await;
    candidate.close().await;
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn existing_workspace_open_does_not_initialize_a_current_schema_without_a_native_root() {
    let fixture = Fixture::new();
    let directory = fixture.directory.join("no-root");
    std::fs::create_dir(&directory).unwrap();
    let path = directory.join("rustman.db");
    let client =
        TursoStorageClient::create_new(&fixture.executable, &path, StorageLimits::default())
            .await
            .unwrap();
    client.close().await;
    let client = fixture.open(&path).await.unwrap();
    let records = Arc::new(client.clone());
    assert!(NativeWorkspaceStore::open_existing(records.clone())
        .await
        .is_err());
    assert!(NativeInstallationRepository::new(records)
        .load()
        .await
        .unwrap()
        .is_none());
    client.close().await;
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_candidate_preflight_retains_its_lease_without_changing_either_database() {
    let fixture = Fixture::new();
    let (_, source, source_id) = fixture.create("active").await;
    let current = DesktopWorkspace::load(source_id, Arc::new(source.clone()))
        .await
        .unwrap();
    let (path, candidate, candidate_id) = fixture.create("candidate").await;
    let other = DesktopWorkspace::load(candidate_id, Arc::new(candidate.clone()))
        .await
        .unwrap();
    other
        .create_collection(None, "Candidate collection".into())
        .await
        .unwrap();
    drop(other);
    candidate.close().await;
    let bytes = std::fs::read(&path).unwrap();
    let prepared = fixture.prepare(&path).await.unwrap();
    assert_eq!(prepared.inspection().workspace_id, candidate_id);
    assert_eq!(prepared.inspection().collections, 1);
    assert!(
        fixture.open(&path).await.is_err(),
        "preflight retains the candidate lease"
    );
    assert!(current
        .projection()
        .await
        .unwrap()
        .workspace
        .collections
        .is_empty());
    current
        .create_collection(None, "Source still accepts writes".into())
        .await
        .unwrap();
    prepared.cancel().await;
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let reopened = fixture.prepare(&path).await.unwrap();
    assert_eq!(reopened.inspection().collections, 1);
    reopened.cancel().await;
    assert_eq!(
        current
            .projection()
            .await
            .unwrap()
            .workspace
            .collections
            .len(),
        1
    );
    drop(current);
    source.close().await;
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_candidate_failed_preflight_reaps_only_the_candidate_owner() {
    use rustman_application::{
        desktop::{DesktopRepository, DesktopState, DesktopTab},
        domain::{DraftId, RequestId},
    };
    let fixture = Fixture::new();
    let (_, source, source_id) = fixture.create("active").await;
    let current = DesktopWorkspace::load(source_id, Arc::new(source.clone()))
        .await
        .unwrap();
    let (path, candidate, candidate_id) = fixture.create("invalid-candidate").await;
    let mut desktop = DesktopState::empty(candidate_id);
    let request_id = RequestId::new();
    desktop.open_requests.push(DesktopTab {
        request_id,
        recovery_draft: Some(DraftId::new()),
    });
    desktop.active_request = Some(request_id);
    DesktopRepository::new(candidate_id, Arc::new(candidate.clone()))
        .save(&desktop, None)
        .await
        .unwrap();
    candidate.close().await;
    let before = std::fs::read(&path).unwrap();
    assert!(fixture.prepare(&path).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // A failed validation must not leave a hidden owner holding the rejected directory.
    let reopened = fixture.open(&path).await.unwrap();
    assert_eq!(
        DesktopRepository::new(candidate_id, Arc::new(reopened.clone()))
            .load()
            .await
            .unwrap()
            .unwrap()
            .value,
        desktop
    );
    current
        .create_collection(None, "Still usable after failure".into())
        .await
        .unwrap();
    drop(current);
    source.close().await;
    reopened.close().await;
}

#[tokio::test]
#[ignore = "requires the separately built rustman-storaged executable"]
async fn workspace_candidate_isolation_rejects_outside_and_symlinked_directories_before_open() {
    let fixture = Fixture::new();
    let (path, owner, _) = fixture.create("external").await;
    owner.close().await;
    let allowed = fixture.directory.join("allowed");
    std::fs::create_dir(&allowed).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(ExistingWorkspaceCandidate::prepare(
        &fixture.executable,
        path.parent().unwrap(),
        Some(&allowed),
        StorageLimits::default(),
        None,
    )
    .await
    .is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!allowed.join("rustman.db").exists());
    let missing = ExistingWorkspaceCandidate::prepare(
        &fixture.executable,
        &allowed,
        Some(&allowed),
        StorageLimits::default(),
        None,
    )
    .await
    .err()
    .expect("a directory without a native database must be rejected");
    assert!(missing.to_string().contains("containing rustman.db"));
    assert!(!allowed.join("rustman.db").exists());
    #[cfg(unix)]
    {
        let link = allowed.join("shortcut");
        std::os::unix::fs::symlink(path.parent().unwrap(), &link).unwrap();
        assert!(ExistingWorkspaceCandidate::prepare(
            &fixture.executable,
            &link,
            Some(&allowed),
            StorageLimits::default(),
            None,
        )
        .await
        .is_err());
        let nested = path.parent().unwrap().join("nested");
        std::fs::create_dir(&nested).unwrap();
        assert!(ExistingWorkspaceCandidate::prepare(
            &fixture.executable,
            &link.join("nested"),
            Some(&allowed),
            StorageLimits::default(),
            None,
        )
        .await
        .is_err());
    }
    let reopened = fixture.open(&path).await.unwrap();
    reopened.close().await;
}
