//! An inactive candidate retains its own storage lease until explicit cancellation.
use crate::storage::{StorageLimits, TursoStorageClient};
use rustman_application::{
    documents::StorageError,
    records::RecordStoreHandle,
    workspace_inspection::WorkspaceInspection,
    workspace_selection::{VersionedWorkspaceSelection, WorkspaceSelection},
    workspace_validation::HostStateValidator,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const INSPECTION_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const CREATE_PENDING: &str = ".rustman-workspace-pending";
mod create;

/// No mutable record handle escapes preflight; the host cannot accidentally load
/// editors or start services against a merely inspected candidate.
pub struct ExistingWorkspaceCandidate {
    owner: TursoStorageClient,
    directory: PathBuf,
    inspection: WorkspaceInspection,
    selection: WorkspaceSelection,
}

impl ExistingWorkspaceCandidate {
    /// `allowed_root` confines acceptance/test hosts to their explicitly owned tree.
    /// Canonical containment is checked before opening the database, including symlink ancestors.
    pub async fn prepare(
        executable: &Path,
        directory: &Path,
        allowed_root: Option<&Path>,
        limits: StorageLimits,
        host: Option<&dyn HostStateValidator>,
    ) -> Result<Self, StorageError> {
        let directory = candidate_directory(directory, allowed_root).await?;
        validate_candidate_database(&directory).await?;
        let owner =
            TursoStorageClient::connect_existing(executable, &directory.join("rustman.db"), limits)
                .await?;
        let inspected = tokio::time::timeout(
            INSPECTION_TIMEOUT,
            WorkspaceInspection::existing(Arc::new(owner.clone()), host),
        )
        .await
        .unwrap_or_else(|_| {
            Err(StorageError::InvalidInput(
                "Workspace inspection timed out; no changes were written".into(),
            ))
        });
        match inspected {
            Ok(inspection) => {
                let selection = WorkspaceSelection::new(inspection.workspace_id, directory.clone());
                match selection {
                    Ok(selection) => Ok(Self {
                        owner,
                        directory,
                        inspection,
                        selection,
                    }),
                    Err(error) => {
                        owner.close().await;
                        Err(error)
                    }
                }
            }
            Err(error) => {
                owner.close().await;
                Err(error)
            }
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn inspection(&self) -> &WorkspaceInspection {
        &self.inspection
    }

    pub fn selection(&self) -> &WorkspaceSelection {
        &self.selection
    }

    /// Consumes a live candidate only after its exact publication has been acknowledged.
    /// The command identity rejects stale receipts even for the same path and domain IDs.
    pub async fn activate(
        self,
        receipt: &VersionedWorkspaceSelection,
    ) -> Result<SelectedWorkspace, StorageError> {
        if receipt.value != self.selection {
            self.cancel().await;
            return Err(StorageError::Conflict);
        }
        Ok(SelectedWorkspace {
            owner: self.owner,
            selection: receipt.value.clone(),
            inspection: self.inspection,
        })
    }

    /// Releases only this candidate's process and lease. Never deletes the selected directory.
    pub async fn cancel(self) {
        self.owner.close().await;
    }
}

/// An explicitly selected owner. This object never follows another selection record in its database.
pub struct SelectedWorkspace {
    owner: TursoStorageClient,
    selection: WorkspaceSelection,
    inspection: WorkspaceInspection,
}

impl SelectedWorkspace {
    /// Restart opens exactly the persisted directory/root, not a replacement or a fallback.
    pub async fn reopen(
        executable: &Path,
        selection: WorkspaceSelection,
        allowed_root: Option<&Path>,
        limits: StorageLimits,
        host: Option<&dyn HostStateValidator>,
    ) -> Result<Self, StorageError> {
        let candidate = ExistingWorkspaceCandidate::prepare(
            executable,
            &selection.directory,
            allowed_root,
            limits,
            host,
        )
        .await?;
        if candidate.directory != selection.directory
            || candidate.inspection.workspace_id != selection.workspace_id
        {
            candidate.cancel().await;
            return Err(StorageError::InvalidDocument);
        }
        Ok(Self {
            owner: candidate.owner,
            selection,
            inspection: candidate.inspection,
        })
    }
    pub fn records(&self) -> RecordStoreHandle {
        Arc::new(self.owner.clone())
    }
    pub fn selection(&self) -> &WorkspaceSelection {
        &self.selection
    }
    pub fn inspection(&self) -> &WorkspaceInspection {
        &self.inspection
    }
    pub async fn close(self) {
        self.owner.close().await;
    }
}

async fn candidate_directory(
    directory: &Path,
    allowed_root: Option<&Path>,
) -> Result<PathBuf, StorageError> {
    if !directory.is_absolute() {
        return Err(StorageError::InvalidInput(
            "Select an absolute existing workspace directory".into(),
        ));
    }
    let metadata = tokio::fs::symlink_metadata(directory)
        .await
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                StorageError::NotFound
            } else {
                StorageError::Unavailable
            }
        })?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(StorageError::InvalidInput(
            "Select a workspace directory, not a file or symbolic link".into(),
        ));
    }
    let directory = tokio::fs::canonicalize(directory)
        .await
        .map_err(|_| StorageError::Unavailable)?;
    if let Some(root) = allowed_root {
        if !root.is_absolute() {
            return Err(StorageError::InvalidInput(
                "Candidate isolation requires an absolute root".into(),
            ));
        }
        let root = tokio::fs::canonicalize(root)
            .await
            .map_err(|_| StorageError::Unavailable)?;
        if !directory.starts_with(root) {
            return Err(StorageError::InvalidInput(
                "The candidate is outside this host's isolated workspace root".into(),
            ));
        }
    }
    Ok(directory)
}

async fn validate_candidate_database(directory: &Path) -> Result<(), StorageError> {
    // Friendly preflight only; the worker repeats validation under its exclusive lease.
    let database = tokio::fs::symlink_metadata(directory.join("rustman.db"))
        .await
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                StorageError::InvalidInput(
                    "Select a native workspace directory containing rustman.db; no database was created".into(),
                )
            } else {
                StorageError::Unavailable
            }
        })?;
    if !database.is_file() || database.file_type().is_symlink() || database.len() == 0 {
        return Err(StorageError::InvalidInput(
            "The selected directory must contain a nonempty regular rustman.db file".into(),
        ));
    }
    Ok(())
}
