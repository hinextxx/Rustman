//! Desktop composition only. Storage transport and serialization live in the independent core.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustman_application::documents::DocumentStore;
pub(crate) use rustman_application::documents::{
    DocumentKey, DocumentStoreHandle, StorageError as JsonRepositoryError,
};
pub(crate) use rustman_application::migration::QuiescentSourceHandle;
use rustman_application::{
    migration::{
        ActivationCandidate, ActivationReceipt, ActivationRepository, ActivationState,
        BackupRepository, ConversionTargetCoordinator, FreshTargetFactoryHandle,
        ManifestRepository, RetainedBackup, SourceBackupCoordinator, TargetMutationSet,
    },
    records::RecordStoreHandle,
    startup::{
        MigrationSource, NativeStartupSelection, NativeStartupSelector, NativeWorkspaceStore,
    },
};
use rustman_infrastructure::migration::TursoFreshTargetFactory;
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use tokio::sync::RwLock;
use rustman_infrastructure::workspace_open::SelectedWorkspace;
mod selection;

const STORAGE_DAEMON_ENV: &str = "RUSTMAN_STORAGED_PATH";

pub(crate) fn workspace_restore_factory(parent: PathBuf) -> Result<rustman_infrastructure::workspace_restore::TursoRestoreFactory, String> {
    let executable = resolve_storage_daemon_path()
        .ok_or("rustman-storaged was not found; rebuild the matching storage helper")?
        .canonicalize().map_err(|_| "Cannot resolve the storage helper".to_string())?;
    rustman_infrastructure::workspace_restore::TursoRestoreFactory::new(executable, parent, StorageLimits::default())
        .map_err(|error| error.to_string())
}

pub(crate) async fn open_native_storage() -> Result<NativeStorageOpen, String> {
    let paths = storage_paths().await?;
    let allowed_root = crate::gui::installation::workspace_candidate_root()?;
    open_native_storage_at(paths, allowed_root).await
}

async fn open_native_storage_at(paths: StoragePaths, allowed_root: Option<PathBuf>) -> Result<NativeStorageOpen, String> {
    let owner =
        TursoStorageClient::connect(&paths.executable, &paths.database, StorageLimits::default())
            .await
            .map_err(|error| error.to_string())?;
    let documents: DocumentStoreHandle = Arc::new(owner.clone());
    let source = FencedSourceStore::new(documents);
    let records: RecordStoreHandle = Arc::new(owner.clone());
    let manager = crate::gui::workspaces::WorkspaceManager::new(records.clone(), paths.executable.clone(), paths.database.parent().ok_or("Installation has no directory")?.to_path_buf(), allowed_root.clone());
    let selected = selection::open_selected(&paths.executable, &paths.database, records.clone(), allowed_root.as_deref()).await;
    let selected = match selected {
        Ok(selected) => selected,
        Err(error) => {
            return Ok(NativeStorageOpen::WorkspaceRecoveryRequired(WorkspaceRecoverySession {
                owner, manager,
                message: format!("Selected workspace could not be opened: {error}. No fallback workspace was opened. Open another native workspace in Settings to recover explicitly."),
            }));
        }
    };
    let workspace_manager = Some(manager);
    let targets = Arc::new(
        TursoFreshTargetFactory::new(
            paths.executable.clone(),
            paths.target_root,
            StorageLimits::default(),
        )
        .map_err(|error| error.to_string())?,
    );
    let backups: FreshTargetFactoryHandle = Arc::new(
        TursoFreshTargetFactory::new(
            paths.executable,
            paths.backup_root,
            StorageLimits::default(),
        )
        .map_err(|error| error.to_string())?,
    );
    let selection = if let Some((workspace, selected)) = selected {
        let context = NativeStorageContext { owner, records, source, targets, backups, workspace_manager };
        return Ok(NativeStorageOpen::Ready(NativeStorageSession { context, workspace, selected }));
    } else {
        NativeStartupSelector::new(records.clone(), source.migration_source(), targets.clone())
            .select()
            .await
    };
    let context = NativeStorageContext {
        owner,
        records,
        source,
        targets,
        backups,
        workspace_manager,
    };
    match selection {
        Ok(NativeStartupSelection::Ready(workspace)) => {
            Ok(NativeStorageOpen::Ready(NativeStorageSession {
                context,
                workspace,
                selected: None,
            }))
        }
        Ok(NativeStartupSelection::MigrationRequired(source)) => Ok(
            NativeStorageOpen::MigrationRequired(NativeMigrationSession { context, source }),
        ),
        Ok(NativeStartupSelection::ActivationRecoveryRequired(receipt)) => {
            Ok(NativeStorageOpen::ActivationRecoveryRequired(
                NativeRecoverySession { context, receipt },
            ))
        }
        Err(error) => {
            context.owner.close().await;
            Err(error.to_string())
        }
    }
}

pub(crate) enum NativeStorageOpen {
    Ready(NativeStorageSession),
    WorkspaceRecoveryRequired(WorkspaceRecoverySession),
    MigrationRequired(NativeMigrationSession),
    ActivationRecoveryRequired(NativeRecoverySession),
}

pub(crate) struct WorkspaceRecoverySession {
    owner: TursoStorageClient,
    pub(crate) manager: crate::gui::workspaces::WorkspaceManager,
    pub(crate) message: String,
}

impl WorkspaceRecoverySession {
    pub(crate) async fn close(mut self) {
        self.manager.close().await;
        self.owner.close().await;
    }
}

pub(crate) struct NativeStorageSession {
    context: NativeStorageContext,
    workspace: NativeWorkspaceStore,
    selected: Option<SelectedWorkspace>,
}

impl NativeStorageSession {
    pub(crate) async fn take_workspace_manager(&mut self) -> Result<Option<crate::gui::workspaces::WorkspaceManager>, String> {
        let Some(manager) = self.context.workspace_manager.as_mut() else { return Ok(None) };
        let directory = if let Some(selected) = &self.selected {
            selected.selection().directory.clone()
        } else if let Some(receipt) = self.workspace.retained_target() {
            self.context.targets.directory(receipt)
        } else {
            manager.installation().to_path_buf()
        };
        manager.set_active(self.workspace.workspace_id(), directory, self.workspace.records()).await?;
        Ok(self.context.workspace_manager.take())
    }
    pub(crate) fn workspace_id(&self) -> rustman_application::domain::WorkspaceId {
        self.workspace.workspace_id()
    }

    pub(crate) fn records(&self) -> RecordStoreHandle {
        self.workspace.records()
    }

    pub(crate) async fn close(self) -> Result<(), String> {
        let workspace_result = self
            .workspace
            .close()
            .await
            .map_err(|error| error.to_string());
        if let Some(selected) = self.selected { selected.close().await; }
        self.context.owner.close().await;
        workspace_result
    }
}

pub(crate) struct NativeMigrationSession {
    context: NativeStorageContext,
    source: MigrationSource,
}

impl NativeMigrationSession {
    pub(crate) fn preview(&self) -> Result<String, String> {
        crate::gui::native_migration::inventory::inspect(self.source.bundle())
            .map(|manifest| manifest.display_text())
            .map_err(|error| error.to_string())
    }

    pub(crate) async fn migrate_safely(
        mut self,
    ) -> Result<NativeStorageSession, Box<NativeMigrationFailure>> {
        match self.migrate_safely_inner().await {
            Ok(workspace) => Ok(NativeStorageSession {
                context: self.context,
                workspace,
                selected: None,
            }),
            Err(message) => Err(Box::new(NativeMigrationFailure {
                session: self,
                message,
            })),
        }
    }

    async fn migrate_safely_inner(&mut self) -> Result<NativeWorkspaceStore, String> {
        let manifest = crate::gui::native_migration::inventory::inspect(self.source.bundle())
            .map_err(|error| {
                format!("The saved workspace cannot be inventoried safely: {error}")
            })?;
        let (mut plan, _) =
            crate::gui::native_migration::payloads::prepare_plan(self.source.bundle(), &manifest)
                .map_err(|error| {
                    format!("The saved workspace cannot be mapped without data loss: {error}")
                })?;
        let resolution = crate::gui::native_migration::resolution::safe_resolution(&manifest)
            .map_err(|error| error.to_string())?;
        plan.apply_resolution(&manifest, resolution)
            .map_err(|error| error.to_string())?;
        let report = plan
            .dry_run(&manifest, self.source.bundle())
            .map_err(|error| error.to_string())?;
        if !report.fits_atomic_target {
            return Err(format!(
                "Native migration dry run has {} blocker(s): {:?}",
                report.blocker_count, report.issues
            ));
        }
        ManifestRepository::new(self.context.records.clone())
            .save(&manifest, None, self.source.bundle())
            .await
            .map_err(|error| error.to_string())?;

        let backup_owner = self
            .context
            .backups
            .create_new(manifest.id)
            .await
            .map_err(|error| error.to_string())?;
        let backup = match SourceBackupCoordinator::new(
            self.context.source.migration_source(),
            backup_owner.records(),
        )
        .create(&manifest)
        .await
        {
            Ok(backup) => backup,
            Err(error) => {
                let cleanup = backup_owner.discard().await;
                return Err(cleanup
                    .err()
                    .map_or_else(|| error.to_string(), |cleanup| cleanup.to_string()));
            }
        };
        let backup_receipt = backup.receipt().clone();
        let retained_backup = backup_owner
            .retain()
            .await
            .map_err(|error| error.to_string())?;
        let mutations = match TargetMutationSet::build(&manifest, &plan, &backup) {
            Ok(mutations) => mutations,
            Err(error) => {
                let _ = discard_retained(&self.context.backups, &retained_backup).await;
                return Err(error.to_string());
            }
        };
        let prepared = match ConversionTargetCoordinator::new(self.context.targets.clone())
            .prepare(&mutations)
            .await
        {
            Ok(prepared) => prepared,
            Err(error) => {
                let _ = discard_retained(&self.context.backups, &retained_backup).await;
                return Err(error.to_string());
            }
        };
        let retained_target = prepared.retain().await.map_err(|error| error.to_string())?;
        let candidate = ActivationCandidate {
            migration_id: manifest.id,
            backup: RetainedBackup {
                store: retained_backup.clone(),
                backup: backup_receipt,
            },
            target: retained_target.clone(),
        };
        let activations = ActivationRepository::new(self.context.records.clone());
        let prepared_activation = match activations.register(candidate).await {
            Ok(receipt) => receipt,
            Err(error) => {
                let _ = discard_retained(&self.context.targets, &retained_target.store).await;
                let _ = discard_retained(&self.context.backups, &retained_backup).await;
                return Err(error.to_string());
            }
        };
        activations
            .activate(prepared_activation.revision)
            .await
            .map_err(|error| error.to_string())?;
        self.open_selected_workspace().await
    }

    async fn open_selected_workspace(&self) -> Result<NativeWorkspaceStore, String> {
        match NativeStartupSelector::new(
            self.context.records.clone(),
            self.context.source.migration_source(),
            self.context.targets.clone(),
        )
        .select()
        .await
        .map_err(|error| error.to_string())?
        {
            NativeStartupSelection::Ready(workspace) => Ok(workspace),
            NativeStartupSelection::MigrationRequired(_) => {
                Err("Native migration did not create an activation receipt".into())
            }
            NativeStartupSelection::ActivationRecoveryRequired(_) => {
                Err("Native migration activation requires recovery".into())
            }
        }
    }

    pub(crate) async fn close(self) {
        self.context.owner.close().await;
    }
}

pub(crate) struct NativeMigrationFailure {
    pub(crate) session: NativeMigrationSession,
    pub(crate) message: String,
}

pub(crate) struct NativeRecoverySession {
    context: NativeStorageContext,
    receipt: ActivationReceipt,
}

impl NativeRecoverySession {
    pub(crate) async fn recover(mut self) -> Result<NativeStorageSession, Box<NativeRecoveryFailure>> {
        match self.recover_inner().await {
            Ok(workspace) => Ok(NativeStorageSession {
                context: self.context,
                workspace,
                selected: None,
            }),
            Err(message) => Err(Box::new(NativeRecoveryFailure {
                session: self,
                message,
            })),
        }
    }

    async fn recover_inner(&mut self) -> Result<NativeWorkspaceStore, String> {
        let ActivationState::Prepared(candidate) = &self.receipt.state else {
            return Err("Native activation is rolled back or already changing state".into());
        };
        let (_, manifest) = ManifestRepository::new(self.context.records.clone())
            .load(candidate.migration_id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or("Native migration inventory is missing")?;
        let source = self
            .context
            .source
            .migration_source()
            .capture_quiescent()
            .await
            .map_err(|error| error.to_string())?;
        if !manifest.matches_source(&source) {
            return Err("Legacy source changed after native migration preparation".into());
        }
        let (mut plan, _) = crate::gui::native_migration::payloads::prepare_plan(&source, &manifest)
            .map_err(|error| error.to_string())?;
        let resolution = crate::gui::native_migration::resolution::safe_resolution(&manifest)
            .map_err(|error| error.to_string())?;
        plan.apply_resolution(&manifest, resolution)
            .map_err(|error| error.to_string())?;
        let backup_owner = self
            .context
            .backups
            .reopen(&candidate.backup.store)
            .await
            .map_err(|error| error.to_string())?;
        let backup = BackupRepository::new(backup_owner.records())
            .restore(candidate.migration_id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or("Native migration backup is missing")?;
        if backup.receipt() != &candidate.backup.backup {
            let _ = backup_owner.retain().await;
            return Err("Native migration backup receipt does not match".into());
        }
        let mutations = TargetMutationSet::build(&manifest, &plan, &backup)
            .map_err(|error| error.to_string())?;
        backup_owner
            .retain()
            .await
            .map_err(|error| error.to_string())?;
        ConversionTargetCoordinator::new(self.context.targets.clone())
            .reopen(&candidate.target, &mutations)
            .await
            .map_err(|error| error.to_string())?
            .retain()
            .await
            .map_err(|error| error.to_string())?;
        ActivationRepository::new(self.context.records.clone())
            .activate(self.receipt.revision)
            .await
            .map_err(|error| error.to_string())?;
        match NativeStartupSelector::new(
            self.context.records.clone(),
            self.context.source.migration_source(),
            self.context.targets.clone(),
        )
        .select()
        .await
        .map_err(|error| error.to_string())?
        {
            NativeStartupSelection::Ready(workspace) => Ok(workspace),
            _ => Err("Native activation recovery did not select the target".into()),
        }
    }

    pub(crate) async fn close(self) {
        self.context.owner.close().await;
    }
}

pub(crate) struct NativeRecoveryFailure {
    pub(crate) session: NativeRecoverySession,
    pub(crate) message: String,
}

struct NativeStorageContext {
    workspace_manager: Option<crate::gui::workspaces::WorkspaceManager>,
    owner: TursoStorageClient,
    records: RecordStoreHandle,
    source: Arc<FencedSourceStore>,
    targets: Arc<TursoFreshTargetFactory>,
    backups: FreshTargetFactoryHandle,
}

struct StoragePaths {
    executable: PathBuf,
    database: PathBuf,
    target_root: PathBuf,
    backup_root: PathBuf,
}

async fn storage_paths() -> Result<StoragePaths, String> {
    let directory = crate::gui::installation::rustman_storage_dir()?;
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let directory = directory.canonicalize().map_err(|error| error.to_string())?;
        let target_root = directory.join("migration-targets");
        let backup_root = directory.join("migration-backups");
        std::fs::create_dir_all(&target_root).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&backup_root).map_err(|error| error.to_string())?;
        let target_root = target_root
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let backup_root = backup_root
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let executable = resolve_storage_daemon_path()
            .ok_or("rustman-storaged was not found; build the storage daemon or set RUSTMAN_STORAGED_PATH")?
            .canonicalize()
            .map_err(|error| error.to_string())?;
        Ok(StoragePaths {
            executable,
            database: directory.join("rustman.db"),
            target_root,
            backup_root,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn discard_retained(
    factory: &Arc<impl rustman_application::migration::FreshTargetFactory + ?Sized>,
    receipt: &rustman_application::migration::RetainedStoreReceipt,
) -> Result<(), JsonRepositoryError> {
    factory.reopen(receipt).await?.discard().await
}

/// All desktop document writes share this fence; migration capture holds it exclusively.
pub(crate) struct FencedSourceStore {
    inner: DocumentStoreHandle,
    fence: RwLock<()>,
}

impl FencedSourceStore {
    pub(crate) fn new(inner: DocumentStoreHandle) -> Arc<Self> {
        Arc::new(Self {
            inner,
            fence: RwLock::new(()),
        })
    }

    pub(crate) fn migration_source(self: &Arc<Self>) -> QuiescentSourceHandle {
        self.clone()
    }
}

#[async_trait::async_trait]
impl DocumentStore for FencedSourceStore {
    async fn load(&self, key: &DocumentKey) -> Result<Option<String>, JsonRepositoryError> {
        self.inner.load(key).await
    }

    async fn save(&self, key: &DocumentKey, value: &str) -> Result<(), JsonRepositoryError> {
        let _writer = self.fence.read().await;
        self.inner.save(key, value).await
    }
}

#[async_trait::async_trait]
impl rustman_application::migration::QuiescentSourceCapture for FencedSourceStore {
    async fn capture_quiescent(
        &self,
    ) -> Result<rustman_application::migration::SourceBundle, JsonRepositoryError> {
        let _quiescent = self.fence.write().await;
        rustman_application::migration::SourceBundle::capture(self.inner.as_ref()).await
    }
}

fn resolve_storage_daemon_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(STORAGE_DAEMON_ENV).map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    storage_daemon_path_candidates()
        .into_iter()
        .find(|path| path.is_file())
}

fn storage_daemon_path_candidates() -> Vec<PathBuf> {
    let binary_name = if cfg!(windows) {
        "rustman-storaged.exe"
    } else {
        "rustman-storaged"
    };
    std::env::current_exe()
        .map(|executable| crate::gui::installation::helper_candidates(&executable, binary_name))
        .unwrap_or_default()
}
