use rustman_storage_api::records::{
    valid_keys, valid_mutations, RecordKey, RecordMutation, VersionedRecord, MAX_BATCH_BYTES,
};
use turso::{params, transaction::TransactionBehavior, Connection};

use super::{StorageError, TursoDocumentStore};

pub(super) const MIGRATION_002: &str = r"
CREATE TABLE IF NOT EXISTS rustman_records (
    namespace TEXT NOT NULL,
    record_key TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    record_value TEXT,
    PRIMARY KEY (namespace, record_key)
) STRICT;
";

impl TursoDocumentStore {
    /// Lists live records in binary key order; each page is a snapshot, not the entire traversal.
    ///
    /// # Errors
    /// Rejects invalid queries, invalid persisted records, and engine read failures.
    pub async fn list_records(
        &self,
        query: &rustman_storage_api::records::RecordQuery,
    ) -> Result<(Vec<VersionedRecord>, Option<String>), StorageError> {
        if !query.is_valid() {
            return Err(StorageError::InvalidRecords);
        }
        let connection = self.connection.lock().await;
        let mut rows = connection.query(
            "SELECT record_key, revision, record_value FROM rustman_records WHERE namespace = ?1 AND record_key > ?2 AND record_value IS NOT NULL ORDER BY record_key COLLATE BINARY LIMIT ?3",
            params![query.namespace.as_str(), query.after.as_deref().unwrap_or(""), i64::from(query.limit) + 1],
        ).await?;
        let mut records: Vec<VersionedRecord> = Vec::new();
        let mut bytes = 0;
        while let Some(row) = rows.next().await? {
            let value = row.get::<String>(2)?;
            if value.len() > rustman_storage_api::records::MAX_VALUE_BYTES {
                return Err(StorageError::InvalidRecords);
            }
            if records.len() == usize::from(query.limit) || bytes + value.len() > MAX_BATCH_BYTES {
                let next = records.last().map(|r| r.key.key.clone());
                if !query.accepts_page(&records, next.as_deref()) {
                    return Err(StorageError::InvalidRecords);
                }
                return Ok((records, next));
            }
            bytes += value.len();
            records.push(VersionedRecord {
                key: RecordKey {
                    namespace: query.namespace.clone(),
                    key: row.get::<String>(0)?,
                },
                revision: u64::try_from(row.get::<i64>(1)?)
                    .map_err(|_| StorageError::InvalidRecords)?,
                value: Some(value),
            });
        }
        if !query.accepts_page(&records, None) {
            return Err(StorageError::InvalidRecords);
        }
        Ok((records, None))
    }
    /// Returns one consistent snapshot in input order, including missing rows and tombstones.
    ///
    /// # Errors
    /// Rejects invalid keys, oversized results, and engine read/transaction failures.
    pub async fn read_records(
        &self,
        keys: &[RecordKey],
    ) -> Result<Vec<Option<VersionedRecord>>, StorageError> {
        if !valid_keys(keys) {
            return Err(StorageError::InvalidRecords);
        }
        let mut connection = self.connection.lock().await;
        let transaction = connection.transaction().await?;
        let mut records = Vec::with_capacity(keys.len());
        let mut bytes = 0;
        for key in keys {
            let record = read_record(&transaction, key).await?;
            bytes += record
                .as_ref()
                .and_then(|r| r.value.as_ref())
                .map_or(0, String::len);
            if bytes > MAX_BATCH_BYTES {
                return Err(StorageError::InvalidRecords);
            }
            records.push(record);
        }
        transaction.commit().await?;
        Ok(records)
    }

    /// Checks all expectations and writes all rows in the same engine transaction.
    ///
    /// # Errors
    /// Rejects invalid batches, exhausted revisions, revision conflicts, and engine failures.
    pub async fn commit_records(
        &self,
        mutations: &[RecordMutation],
    ) -> Result<Vec<u64>, StorageError> {
        if !valid_mutations(mutations) {
            return Err(StorageError::InvalidRecords);
        }
        let mut connection = self.connection.lock().await;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;
        let mut revisions = Vec::with_capacity(mutations.len());
        for mutation in mutations {
            let current = read_record(&transaction, &mutation.key).await?;
            if current.as_ref().map(|r| r.revision) != mutation.expected_revision {
                transaction.rollback().await?;
                return Err(StorageError::Conflict);
            }
            let revision = mutation.expected_revision.unwrap_or(0) + 1;
            // The API bound guarantees this conversion and prevents signed SQL overflow.
            let sql_revision = i64::try_from(revision).map_err(|_| StorageError::InvalidRecords)?;
            transaction.execute(
                "INSERT INTO rustman_records (namespace, record_key, revision, record_value) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (namespace, record_key) DO UPDATE SET revision = excluded.revision, record_value = excluded.record_value",
                params![mutation.key.namespace.as_str(), mutation.key.key.as_str(), sql_revision, mutation.value.clone()],
            ).await?;
            revisions.push(revision);
        }
        transaction.commit().await?;
        Ok(revisions)
    }
}

async fn read_record(
    connection: &Connection,
    key: &RecordKey,
) -> Result<Option<VersionedRecord>, StorageError> {
    let mut rows = connection.query(
        "SELECT revision, record_value FROM rustman_records WHERE namespace = ?1 AND record_key = ?2",
        params![key.namespace.as_str(), key.key.as_str()],
    ).await?;
    let Some(row) = rows.next().await? else {
        return Ok(None);
    };
    let revision = u64::try_from(row.get::<i64>(0)?).map_err(|_| StorageError::InvalidRecords)?;
    Ok(Some(VersionedRecord {
        key: key.clone(),
        revision,
        value: row.get::<Option<String>>(1)?,
    }))
}
