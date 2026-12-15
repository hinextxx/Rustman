use super::{StorageError, TursoDocumentStore};
use rustman_storage_api::records::{
    RecordKey, RecordSelector, SnapshotScope, VersionedRecord, MAX_BATCH_BYTES,
    MAX_SNAPSHOT_RECORDS,
};
use std::collections::BTreeMap;
use turso::params;

impl TursoDocumentStore {
    /// Captures scoped live records in one transaction, not a sequence of list pages.
    /// Values remain private plaintext; archive validation/redaction belongs to the caller.
    /// # Errors
    /// Rejects invalid scopes or oversized results without returning a partial snapshot.
    pub async fn snapshot_records(
        &self,
        scope: &SnapshotScope,
    ) -> Result<Vec<VersionedRecord>, StorageError> {
        if !scope.is_valid() {
            return Err(StorageError::InvalidRecords);
        }
        let row_limit =
            i64::try_from(MAX_SNAPSHOT_RECORDS + 1).map_err(|_| StorageError::InvalidRecords)?;
        let mut connection = self.connection.lock().await;
        let transaction = connection.transaction().await?;
        let mut selected = BTreeMap::new();
        let mut bytes = 0;
        for selector in &scope.selectors {
            let (predicate, namespace, key) = match selector {
                RecordSelector::Namespace { namespace } => {
                    ("namespace = ?1", namespace.as_str(), "")
                }
                RecordSelector::NamespacePrefix { prefix } => {
                    (
                        "substr(CAST(namespace AS BLOB), 1, length(CAST(?1 AS BLOB))) = CAST(?1 AS BLOB)",
                        prefix.as_str(),
                        "",
                    )
                }
                RecordSelector::Key { key } => (
                    "namespace = ?1 AND record_key = ?2",
                    key.namespace.as_str(),
                    key.key.as_str(),
                ),
            };
            let sql = format!("SELECT namespace, record_key, revision, record_value FROM rustman_records WHERE ({predicate}) AND record_value IS NOT NULL ORDER BY namespace COLLATE BINARY, record_key COLLATE BINARY LIMIT ?3");
            let mut rows = transaction
                .query(&sql, params![namespace, key, row_limit])
                .await?;
            while let Some(row) = rows.next().await? {
                let namespace = row.get::<String>(0)?;
                let key = row.get::<String>(1)?;
                if selected.contains_key(&(namespace.clone(), key.clone())) {
                    continue;
                }
                let value = row.get::<String>(3)?;
                bytes += namespace.len() + key.len() + value.len();
                if selected.len() >= MAX_SNAPSHOT_RECORDS || bytes > MAX_BATCH_BYTES {
                    return Err(StorageError::InvalidRecords);
                }
                let record = VersionedRecord {
                    key: RecordKey {
                        namespace: namespace.clone(),
                        key: key.clone(),
                    },
                    revision: u64::try_from(row.get::<i64>(2)?)
                        .map_err(|_| StorageError::InvalidRecords)?,
                    value: Some(value),
                };
                selected.insert((namespace, key), record);
            }
        }
        let records: Vec<_> = selected.into_values().collect();
        if !scope.accepts_snapshot(&records) {
            return Err(StorageError::InvalidRecords);
        }
        transaction.commit().await?;
        Ok(records)
    }
}
