//! Workspace selection must not initialize or migrate the selected database.
use super::{database_lease, StorageError, TursoDocumentStore, STORAGE_SCHEMA_VERSION};
use std::{path::Path, sync::Arc};
use tokio::sync::Mutex;
use turso::{Builder, Connection};

impl TursoDocumentStore {
    /// Opens an existing current-schema database without running migrations.
    ///
    /// # Errors
    /// Rejects missing, empty, symlinked or non-file targets, old/foreign schemas,
    /// ownership conflicts and engine/I/O failures. It never creates a workspace.
    pub async fn open_existing(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        require_existing_file(path)?;
        let canonical = path.canonicalize()?;
        let lease = Arc::new(database_lease(&canonical)?);
        if let Some(parent) = canonical.parent() {
            for marker in [".rustman-restore-pending", ".rustman-workspace-pending"] {
                match std::fs::symlink_metadata(parent.join(marker)) {
                    Ok(_) => return Err(StorageError::PendingWorkspace),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        let name = canonical.to_str().ok_or(StorageError::InvalidPath)?;

        // Turso 0.7 does not expose an existing-only builder. Check the file
        // under the cooperative owner lease and run only schema reads here.
        require_existing_file(&canonical)?;
        let database = Builder::new_local(name).build().await?;
        let connection = database.connect()?;
        validate_schema(&connection).await?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            _lease: Some(lease),
            restore_allowed: false,
        })
    }
}

fn require_existing_file(path: &Path) -> Result<(), StorageError> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|_| StorageError::ExistingDatabaseRequired)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() == 0 {
        return Err(StorageError::ExistingDatabaseRequired);
    }
    Ok(())
}

async fn validate_schema(connection: &Connection) -> Result<(), StorageError> {
    let mut rows = connection
        .query(
            "SELECT COUNT(*), MIN(version), MAX(version) FROM rustman_schema",
            (),
        )
        .await
        .map_err(|_| StorageError::UnsupportedSchema)?;
    let row = rows.next().await?.ok_or(StorageError::UnsupportedSchema)?;
    if row.get::<i64>(0)? != i64::from(STORAGE_SCHEMA_VERSION)
        || row.get::<i64>(1)? != 1
        || row.get::<i64>(2)? != i64::from(STORAGE_SCHEMA_VERSION)
    {
        return Err(StorageError::UnsupportedSchema);
    }
    drop(rows);
    for sql in [
        "SELECT version, applied_at_ms FROM rustman_schema LIMIT 0",
        "SELECT namespace, document_key, document_value, updated_at_ms FROM rustman_documents LIMIT 0",
        "SELECT namespace, record_key, revision, record_value FROM rustman_records LIMIT 0",
    ] {
        connection.query(sql, ()).await.map_err(|_| StorageError::UnsupportedSchema)?;
    }
    Ok(())
}
