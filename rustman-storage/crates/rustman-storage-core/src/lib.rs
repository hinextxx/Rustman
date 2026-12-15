use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rustman_storage_api::{StoredDocument, STORAGE_SCHEMA_VERSION};
use thiserror::Error;
use tokio::sync::Mutex;
use turso::{params, Builder, Connection};

mod records;
mod summaries;
mod snapshot;
mod restore;
mod existing;

const MIGRATION_001: &str = r"
CREATE TABLE IF NOT EXISTS rustman_schema (
    version INTEGER PRIMARY KEY,
    applied_at_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS rustman_documents (
    namespace TEXT NOT NULL,
    document_key TEXT NOT NULL,
    document_value TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (namespace, document_key)
) STRICT;
";

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("database path has no valid UTF-8 representation")]
    InvalidPath,
    #[error("system clock is before the Unix epoch")]
    InvalidClock,
    #[error("invalid or oversized record transaction")]
    InvalidRecords,
    #[error("restore requires a create-new owner with no existing data")]
    RestoreRequiresFreshTarget,
    #[error("record revision conflict; no changes were committed")]
    Conflict,
    #[error("unsupported storage schema version")]
    UnsupportedSchema,
    #[error("the database is already owned by another Rustman storage process")]
    AlreadyOwned,
    #[error("the create-new target already exists or its directory is not empty")]
    TargetExists,
    #[error("opening a workspace requires an existing non-empty regular database file")]
    ExistingDatabaseRequired,
    #[error("the workspace creation or restore is pending and cannot be opened")]
    PendingWorkspace,
    #[error("storage I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Turso database error: {0}")]
    Turso(#[from] turso::Error),
}

#[derive(Clone)]
pub struct TursoDocumentStore {
    connection: Arc<Mutex<Connection>>,
    // Keep the lease until every cloned connection owner has been dropped.
    _lease: Option<Arc<File>>,
    restore_allowed: bool,
}

impl TursoDocumentStore {
    /// # Errors
    /// Rejects unsupported schemas, ownership conflicts, invalid paths, and engine/I/O failures.
    pub async fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        Self::open_reserved(path.as_ref(), false).await
    }

    /// Creates a database only in an existing empty directory and never opens an old target.
    /// # Errors
    /// Rejects memory databases, existing files, non-empty directories, and normal open failures.
    pub async fn create_new(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        reserve_new_database(path)?;
        Self::open_reserved(path, true).await
    }

    async fn open_reserved(path: &Path, restore_allowed: bool) -> Result<Self, StorageError> {
        let lease = if path == Path::new(":memory:") {
            None
        } else {
            Some(Arc::new(database_lease(path)?))
        };
        let path = path.to_str().ok_or(StorageError::InvalidPath)?;
        let database = Builder::new_local(path).build().await?;
        let connection = database.connect()?;
        let store = Self {
            connection: Arc::new(Mutex::new(connection)),
            _lease: lease,
            restore_allowed,
        };
        store.migrate().await?;
        Ok(store)
    }

    /// # Errors
    /// Returns an error if the in-memory engine or schema initialization fails.
    pub async fn in_memory() -> Result<Self, StorageError> {
        Self::open(":memory:").await
    }

    /// # Errors
    /// Returns an error if schema metadata cannot be read.
    pub async fn schema_version(&self) -> Result<u32, StorageError> {
        let connection = self.connection.lock().await;
        let mut rows = connection
            .query("SELECT COALESCE(MAX(version), 0) FROM rustman_schema", ())
            .await?;
        let Some(row) = rows.next().await? else {
            return Ok(0);
        };
        let version = row.get::<i64>(0)?;
        Ok(u32::try_from(version).unwrap_or(0))
    }

    /// # Errors
    /// Returns an error if the engine cannot read or decode the document.
    pub async fn get_document(
        &self,
        namespace: &str,
        key: &str,
    ) -> Result<Option<StoredDocument>, StorageError> {
        let connection = self.connection.lock().await;
        let mut rows = connection
            .query(
                "SELECT document_value, updated_at_ms FROM rustman_documents WHERE namespace = ?1 AND document_key = ?2",
                params![namespace, key],
            )
            .await?;
        rows.next().await?.map_or(Ok(None), |row| {
            Ok(Some(StoredDocument {
                namespace: namespace.to_string(),
                key: key.to_string(),
                value: row.get::<String>(0)?,
                updated_at_ms: row.get::<i64>(1)?,
            }))
        })
    }

    /// # Errors
    /// Returns an error if the timestamp or engine write fails.
    pub async fn put_document(
        &self,
        namespace: &str,
        key: &str,
        value: &str,
    ) -> Result<(), StorageError> {
        let updated_at_ms = unix_time_ms()?;
        self.connection.lock().await
            .execute(
                "INSERT INTO rustman_documents (namespace, document_key, document_value, updated_at_ms) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (namespace, document_key) DO UPDATE SET document_value = excluded.document_value, updated_at_ms = excluded.updated_at_ms",
                params![namespace, key, value, updated_at_ms],
            )
            .await?;
        Ok(())
    }

    /// # Errors
    /// Returns an error if the engine cannot delete the document.
    pub async fn delete_document(&self, namespace: &str, key: &str) -> Result<bool, StorageError> {
        let affected = self
            .connection
            .lock()
            .await
            .execute(
                "DELETE FROM rustman_documents WHERE namespace = ?1 AND document_key = ?2",
                params![namespace, key],
            )
            .await?;
        Ok(affected > 0)
    }

    /// # Errors
    /// Returns an error if the engine cannot read or decode the document list.
    pub async fn list_documents(
        &self,
        namespace: &str,
    ) -> Result<Vec<StoredDocument>, StorageError> {
        let connection = self.connection.lock().await;
        let mut rows = connection
            .query(
                "SELECT document_key, document_value, updated_at_ms FROM rustman_documents WHERE namespace = ?1 ORDER BY updated_at_ms DESC, document_key ASC",
                params![namespace],
            )
            .await?;
        let mut documents = Vec::new();
        while let Some(row) = rows.next().await? {
            documents.push(StoredDocument {
                namespace: namespace.to_string(),
                key: row.get::<String>(0)?,
                value: row.get::<String>(1)?,
                updated_at_ms: row.get::<i64>(2)?,
            });
        }
        Ok(documents)
    }

    async fn migrate(&self) -> Result<(), StorageError> {
        let mut connection = self.connection.lock().await;
        let mut schema = connection
            .query(
                "SELECT name FROM sqlite_schema WHERE type = 'table' AND name = 'rustman_schema'",
                (),
            )
            .await?;
        let exists = schema.next().await?.is_some();
        drop(schema);
        let version = if exists {
            let mut rows = connection
                .query("SELECT COALESCE(MAX(version), 0) FROM rustman_schema", ())
                .await?;
            rows.next()
                .await?
                .ok_or(StorageError::UnsupportedSchema)?
                .get::<i64>(0)?
        } else {
            0
        };
        if !(0..=i64::from(STORAGE_SCHEMA_VERSION)).contains(&version) {
            return Err(StorageError::UnsupportedSchema);
        }
        for (minimum_version, table) in [(1, "rustman_documents"), (2, "rustman_records")] {
            if version >= minimum_version {
                let mut rows = connection
                    .query(
                        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                        params![table],
                    )
                    .await?;
                if rows.next().await?.is_none() {
                    return Err(StorageError::UnsupportedSchema);
                }
            }
        }
        let transaction = connection
            .transaction_with_behavior(turso::transaction::TransactionBehavior::Immediate)
            .await?;
        transaction.execute_batch(MIGRATION_001).await?;
        transaction.execute_batch(records::MIGRATION_002).await?;
        for revision in 1..=STORAGE_SCHEMA_VERSION {
            transaction
                .execute(
                    "INSERT OR IGNORE INTO rustman_schema (version, applied_at_ms) VALUES (?1, ?2)",
                    params![i64::from(revision), unix_time_ms()?],
                )
                .await?;
        }
        transaction.commit().await?;
        Ok(())
    }
}

fn reserve_new_database(path: &Path) -> Result<(), StorageError> {
    if path == Path::new(":memory:") || path.file_name().is_none() {
        return Err(StorageError::InvalidPath);
    }
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() || std::fs::read_dir(parent)?.next().is_some() {
        return Err(StorageError::TargetExists);
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
        .map(|_| ())
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                StorageError::TargetExists
            } else {
                StorageError::Io(error)
            }
        })
}

fn unix_time_ms() -> Result<i64, StorageError> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StorageError::InvalidClock)?;
    i64::try_from(duration.as_millis()).map_err(|_| StorageError::InvalidClock)
}

fn database_lease(path: &Path) -> Result<File, StorageError> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let canonical = if path.exists() {
        path.canonicalize()?
    } else {
        parent
            .canonicalize()?
            .join(path.file_name().ok_or(StorageError::InvalidPath)?)
    };
    let mut lock_path = canonical.into_os_string();
    lock_path.push(".owner.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(StorageError::AlreadyOwned),
        Err(TryLockError::Error(error)) => Err(StorageError::Io(error)),
    }
}
