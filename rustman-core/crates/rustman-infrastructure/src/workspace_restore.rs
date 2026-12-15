//! Owned restore directories stay pending until reopened data has been verified.
use crate::{
    artifact::TokioArtifactReader,
    storage::{StorageLimits, TursoStorageClient},
};
use async_trait::async_trait;
use rustman_application::{
    documents::StorageError,
    domain::StorageReservationId,
    preparation::ArtifactReader,
    records::RecordStoreHandle,
    workspace_backup::{RestorePayload, RestoreTarget, RestoreTargetFactory, RestoredWorkspace},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::io::AsyncWriteExt;

const PENDING: &str = ".rustman-restore-pending";

pub(crate) async fn reject_pending(database: &Path) -> Result<(), StorageError> {
    let Some(parent) = database.parent() else {
        return Ok(());
    };
    for marker in [PENDING, crate::workspace_open::CREATE_PENDING] {
        match tokio::fs::symlink_metadata(parent.join(marker)).await {
            Ok(_) => Err(StorageError::InvalidInput(
                "This workspace operation is pending; it cannot be opened".into(),
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(StorageError::Unavailable),
        }?;
    }
    Ok(())
}

pub struct TursoRestoreFactory {
    executable: PathBuf,
    root: PathBuf,
    limits: StorageLimits,
}
impl TursoRestoreFactory {
    pub fn new(
        executable: PathBuf,
        root: PathBuf,
        limits: StorageLimits,
    ) -> Result<Self, StorageError> {
        if !executable.is_absolute()
            || !root.is_absolute()
            || !executable.is_file()
            || !root.is_dir()
        {
            return Err(StorageError::InvalidInput(
                "Restore requires an absolute executable and existing parent directory".into(),
            ));
        }
        Ok(Self {
            executable: executable
                .canonicalize()
                .map_err(|_| StorageError::Unavailable)?,
            root: root.canonicalize().map_err(|_| StorageError::Unavailable)?,
            limits,
        })
    }
    pub fn directory(&self, restored: &RestoredWorkspace) -> PathBuf {
        self.target_directory(restored.reservation())
    }
    fn target_directory(&self, id: StorageReservationId) -> PathBuf {
        self.root.join(format!("restore-{id}"))
    }
}

struct Target {
    client: Option<TursoStorageClient>,
    executable: PathBuf,
    directory: PathBuf,
    id: StorageReservationId,
    limits: StorageLimits,
}
impl Target {
    async fn check_marker(&self) -> Result<(), StorageError> {
        let metadata = tokio::fs::symlink_metadata(&self.directory)
            .await
            .map_err(|_| StorageError::Unavailable)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(StorageError::InvalidDocument);
        }
        let path = self.directory.join(PENDING);
        let marker_metadata = tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|_| StorageError::Unavailable)?;
        if !marker_metadata.is_file() || marker_metadata.file_type().is_symlink() {
            return Err(StorageError::InvalidDocument);
        }
        let artifact = TokioArtifactReader
            .read(path.to_str().ok_or(StorageError::InvalidDocument)?, 128)
            .await
            .map_err(|_| StorageError::InvalidDocument)?;
        if artifact.bytes != self.id.to_string().as_bytes() {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }
    async fn close(&mut self) {
        if let Some(client) = self.client.take() {
            client.close().await;
        }
    }
}

#[async_trait]
impl RestoreTarget for Target {
    fn records(&self) -> Result<RecordStoreHandle, StorageError> {
        Ok(Arc::new(
            self.client
                .as_ref()
                .ok_or(StorageError::Unavailable)?
                .clone(),
        ))
    }
    async fn install(&self, payload: &RestorePayload) -> Result<(), StorageError> {
        self.check_marker().await?;
        self.client
            .as_ref()
            .ok_or(StorageError::Unavailable)?
            .restore_snapshot(payload)
            .await
    }
    async fn reopen(&mut self) -> Result<(), StorageError> {
        self.close().await;
        self.check_marker().await?;
        self.client = Some(
            TursoStorageClient::reopen_restore_target(
                &self.executable,
                &self.directory.join("rustman.db"),
                self.limits,
            )
            .await?,
        );
        Ok(())
    }
    async fn finish(mut self: Box<Self>) -> Result<(), StorageError> {
        self.close().await;
        self.check_marker().await?;
        tokio::fs::remove_file(self.directory.join(PENDING))
            .await
            .map_err(|_| StorageError::Unavailable)?;
        #[cfg(unix)]
        {
            let directory = self.directory.clone();
            tokio::task::spawn_blocking(move || std::fs::File::open(directory)?.sync_all())
                .await
                .map_err(|_| StorageError::Unavailable)?
                .map_err(|_| {
                    StorageError::Backend(
                        "Restore verified but directory sync failed; do not retry automatically"
                            .into(),
                    )
                })?;
        }
        Ok(())
    }
    async fn discard(mut self: Box<Self>) -> Result<(), StorageError> {
        self.close().await;
        self.check_marker().await?;
        tokio::fs::remove_dir_all(&self.directory)
            .await
            .map_err(|_| StorageError::Backend("Cannot remove isolated pending restore".into()))
    }
}

#[async_trait]
impl RestoreTargetFactory for TursoRestoreFactory {
    async fn create_new(
        &self,
        id: StorageReservationId,
    ) -> Result<Box<dyn RestoreTarget>, StorageError> {
        let directory = self.target_directory(id);
        let create_path = directory.clone();
        tokio::task::spawn_blocking(move || {
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(create_path)
        })
        .await
        .map_err(|_| StorageError::Unavailable)?
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                StorageError::Conflict
            } else {
                StorageError::Unavailable
            }
        })?;
        let client = match TursoStorageClient::create_new(
            &self.executable,
            &directory.join("rustman.db"),
            self.limits,
        )
        .await
        {
            Ok(client) => client,
            Err(error) => {
                let _ = tokio::fs::remove_dir_all(&directory).await;
                return Err(error);
            }
        };
        let mut target = Target {
            client: Some(client),
            executable: self.executable.clone(),
            directory,
            id,
            limits: self.limits,
        };
        let written = async {
            let mut options = tokio::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options.open(target.directory.join(PENDING)).await?;
            file.write_all(id.to_string().as_bytes()).await?;
            file.sync_all().await
        }
        .await;
        if written.is_err() {
            target.close().await;
            let _ = tokio::fs::remove_dir_all(&target.directory).await;
            return Err(StorageError::Backend(
                "Cannot reserve isolated restore directory".into(),
            ));
        }
        Ok(Box::new(target))
    }
}
