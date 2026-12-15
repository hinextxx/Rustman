//! Create-new Turso migration targets with isolated, bounded cleanup ownership.
use crate::storage::{StorageLimits, TursoStorageClient};
use async_trait::async_trait;
use rustman_application::{
    documents::StorageError,
    domain::MigrationId,
    migration::{DisposableTarget, FreshTargetFactory, RetainedStoreReceipt},
    records::RecordStoreHandle,
};
use std::{path::PathBuf, sync::Arc};

pub struct TursoFreshTargetFactory {
    executable: PathBuf,
    root: PathBuf,
    limits: StorageLimits,
}

impl TursoFreshTargetFactory {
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
                "Absolute storage executable and existing target root are required".into(),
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
}

struct TursoDisposableTarget {
    client: TursoStorageClient,
    directory: PathBuf,
    receipt: RetainedStoreReceipt,
}

#[async_trait]
impl DisposableTarget for TursoDisposableTarget {
    fn records(&self) -> RecordStoreHandle {
        Arc::new(self.client.clone())
    }

    async fn retain(self: Box<Self>) -> Result<RetainedStoreReceipt, StorageError> {
        self.client.close().await;
        Ok(self.receipt)
    }

    async fn discard(self: Box<Self>) -> Result<(), StorageError> {
        self.client.close().await;
        let directory = self.directory;
        tokio::task::spawn_blocking(move || std::fs::remove_dir_all(directory))
            .await
            .map_err(|_| StorageError::Unavailable)?
            .map_err(|_| StorageError::Backend("Cannot discard isolated migration target".into()))
    }
}

#[async_trait]
impl FreshTargetFactory for TursoFreshTargetFactory {
    async fn create_new(
        &self,
        migration_id: MigrationId,
    ) -> Result<Box<dyn DisposableTarget>, StorageError> {
        let receipt = RetainedStoreReceipt::new(migration_id);
        let directory = self.directory(&receipt);
        let create_directory = directory.clone();
        tokio::task::spawn_blocking(move || std::fs::create_dir(&create_directory))
            .await
            .map_err(|_| StorageError::Unavailable)?
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    StorageError::Conflict
                } else {
                    StorageError::Backend("Cannot create isolated migration target".into())
                }
            })?;
        let database = directory.join("rustman.db");
        match TursoStorageClient::create_new(&self.executable, &database, self.limits).await {
            Ok(client) => {
                let marker = directory.join("reservation");
                let reservation = receipt.reservation_id().to_string();
                let reserved = tokio::task::spawn_blocking(move || {
                    use std::io::Write;
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(marker)?;
                    file.write_all(reservation.as_bytes())?;
                    file.sync_all()
                })
                .await
                .is_ok_and(|result| result.is_ok());
                if reserved {
                    Ok(Box::new(TursoDisposableTarget {
                        client,
                        directory,
                        receipt,
                    }))
                } else {
                    client.close().await;
                    let _ = std::fs::remove_dir_all(&directory);
                    Err(StorageError::Backend(
                        "Cannot reserve isolated migration target".into(),
                    ))
                }
            }
            Err(error) => {
                let cleanup = directory;
                let removed = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(cleanup))
                    .await
                    .is_ok_and(|result| result.is_ok());
                if removed {
                    Err(error)
                } else {
                    Err(StorageError::Backend(
                        "Cannot discard failed create-new migration target".into(),
                    ))
                }
            }
        }
    }

    async fn reopen(
        &self,
        receipt: &RetainedStoreReceipt,
    ) -> Result<Box<dyn DisposableTarget>, StorageError> {
        let directory = self.directory(receipt);
        if !directory.is_dir() {
            return Err(StorageError::NotFound);
        }
        let marker = directory.join("reservation");
        let expected = receipt.reservation_id().to_string();
        let matches = tokio::task::spawn_blocking(move || {
            std::fs::read_to_string(marker).is_ok_and(|actual| actual == expected)
        })
        .await
        .map_err(|_| StorageError::Unavailable)?;
        if !matches {
            return Err(StorageError::Conflict);
        }
        let client = TursoStorageClient::connect(
            &self.executable,
            &directory.join("rustman.db"),
            self.limits,
        )
        .await?;
        Ok(Box::new(TursoDisposableTarget {
            client,
            directory,
            receipt: receipt.clone(),
        }))
    }
}

impl TursoFreshTargetFactory {
    pub fn directory(&self, receipt: &RetainedStoreReceipt) -> PathBuf {
        self.root.join(format!("native-{}", receipt.migration_id()))
    }
}
