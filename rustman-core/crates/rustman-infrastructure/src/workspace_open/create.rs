use super::*;
use rustman_application::{
    domain::{catalog::validate_name, StorageReservationId, WorkspaceId},
    installation::NativeInstallationRepository,
};
use tokio::io::AsyncWriteExt;

impl ExistingWorkspaceCandidate {
    /// Creates a new private child, never a database in a caller-selected existing directory.
    /// Failure preserves a pending reservation for diagnosis; cancellation never deletes data.
    pub async fn create_new(
        executable: &Path,
        parent: &Path,
        name: String,
        allowed_root: Option<&Path>,
        limits: StorageLimits,
    ) -> Result<Self, StorageError> {
        validate_name(&name).map_err(|message| StorageError::InvalidInput(message.into()))?;
        if !executable.is_absolute() || !executable.is_file() {
            return Err(StorageError::InvalidInput(
                "A matching absolute storage helper is required".into(),
            ));
        }
        let parent = candidate_directory(parent, allowed_root).await?;
        let reservation = StorageReservationId::new();
        let directory = parent.join(format!("workspace-{reservation}"));
        let path = directory.clone();
        tokio::task::spawn_blocking(move || {
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(path)
        })
        .await
        .map_err(|_| StorageError::Unavailable)?
        .map_err(|_| {
            StorageError::Backend("Cannot reserve a private workspace directory".into())
        })?;
        sync_directory(&parent).await?;
        let owner =
            TursoStorageClient::create_new(executable, &directory.join("rustman.db"), limits)
                .await?;
        let result = async {
            let mut options = tokio::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut marker = options
                .open(directory.join(CREATE_PENDING))
                .await
                .map_err(|_| StorageError::Unavailable)?;
            marker
                .write_all(reservation.to_string().as_bytes())
                .await
                .map_err(|_| StorageError::Unavailable)?;
            marker
                .sync_all()
                .await
                .map_err(|_| StorageError::Unavailable)?;
            drop(marker);
            sync_directory(&directory).await?;

            let records = Arc::new(owner.clone());
            NativeInstallationRepository::new(records.clone())
                .create_workspace(WorkspaceId::new(), name)
                .await?;
            let inspection = WorkspaceInspection::existing(records, None).await?;
            let selection = WorkspaceSelection::new(inspection.workspace_id, directory.clone())?;
            tokio::fs::remove_file(directory.join(CREATE_PENDING))
                .await
                .map_err(|_| StorageError::Unavailable)?;
            sync_directory(&directory).await?;
            Ok((inspection, selection))
        }
        .await;
        match result {
            Ok((inspection, selection)) => Ok(Self {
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
}

async fn sync_directory(path: &Path) -> Result<(), StorageError> {
    #[cfg(unix)]
    {
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || std::fs::File::open(path)?.sync_all())
            .await
            .map_err(|_| StorageError::Unavailable)?
            .map_err(|_| {
                StorageError::Backend(
                    "Workspace directory sync failed; do not retry automatically".into(),
                )
            })?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
