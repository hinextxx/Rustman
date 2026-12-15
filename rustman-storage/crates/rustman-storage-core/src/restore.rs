use super::{StorageError, TursoDocumentStore};
use rustman_storage_api::records::{SnapshotScope, VersionedRecord};
use turso::{params, transaction::TransactionBehavior};

impl TursoDocumentStore {
    /// Restores exact live values/revisions only into an empty create-new owner.
    /// This does not select a workspace or copy any installation activation state.
    /// # Errors
    /// Rejects normal/reopened owners, existing data, malformed or oversized input,
    /// and engine errors. All inserts commit atomically or none do.
    pub async fn restore_records(
        &self,
        scope: &SnapshotScope,
        records: &[VersionedRecord],
    ) -> Result<usize, StorageError> {
        if !self.restore_allowed {
            return Err(StorageError::RestoreRequiresFreshTarget);
        }
        if records.is_empty() || !scope.accepts_snapshot(records) {
            return Err(StorageError::InvalidRecords);
        }
        let mut connection = self.connection.lock().await;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;
        let mut rows = transaction.query(
            "SELECT EXISTS(SELECT 1 FROM rustman_records) OR EXISTS(SELECT 1 FROM rustman_documents)", (),
        ).await?;
        let occupied = rows
            .next()
            .await?
            .ok_or(StorageError::InvalidRecords)?
            .get::<i64>(0)?
            != 0;
        drop(rows);
        if occupied {
            transaction.rollback().await?;
            return Err(StorageError::RestoreRequiresFreshTarget);
        }
        for record in records {
            transaction.execute(
                "INSERT INTO rustman_records (namespace, record_key, revision, record_value) VALUES (?1, ?2, ?3, ?4)",
                params![record.key.namespace.as_str(), record.key.key.as_str(),
                    i64::try_from(record.revision).map_err(|_| StorageError::InvalidRecords)?,
                    record.value.as_deref()],
            ).await?;
        }
        transaction.commit().await?;
        Ok(records.len())
    }
}
