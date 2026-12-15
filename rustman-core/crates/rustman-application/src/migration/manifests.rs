use super::{InventoryManifest, SourceBundle};
use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use rustman_domain::MigrationId;

const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

/// Explicit inventory storage, separate from legacy sources and native entity repositories.
pub struct ManifestRepository {
    records: RecordStoreHandle,
}
impl ManifestRepository {
    pub fn new(records: RecordStoreHandle) -> Self {
        Self { records }
    }

    pub async fn load(
        &self,
        id: MigrationId,
    ) -> Result<Option<(RecordRevision, InventoryManifest)>, StorageError> {
        let mut rows = self.records.read(&[key(id)]).await?;
        if rows.len() != 1 {
            return Err(StorageError::InvalidDocument);
        }
        let Some(record) = rows.pop().flatten() else {
            return Ok(None);
        };
        let Some(value) = record.value else {
            return Ok(None);
        };
        if value.len() > MAX_MANIFEST_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let manifest: InventoryManifest =
            serde_json::from_str(&value).map_err(|_| StorageError::InvalidDocument)?;
        manifest.validate()?;
        if manifest.id != id {
            return Err(StorageError::InvalidDocument);
        }
        Ok(Some((record.revision, manifest)))
    }

    /// Success is acknowledged CAS storage of an inventory, never approval to activate a database.
    pub async fn save(
        &self,
        manifest: &InventoryManifest,
        expected: Option<RecordRevision>,
        source: &SourceBundle,
    ) -> Result<RecordRevision, StorageError> {
        manifest.validate()?;
        if !manifest.matches_source(source) {
            return Err(StorageError::Conflict);
        }
        match self.load(manifest.id).await? {
            Some((revision, saved)) if saved == *manifest && Some(revision) == expected => {}
            None if expected.is_none() => {}
            _ => return Err(StorageError::Conflict),
        }
        let value = serde_json::to_string(manifest).map_err(|_| StorageError::InvalidDocument)?;
        if value.len() > MAX_MANIFEST_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let revisions = self
            .records
            .commit(&[RecordMutation {
                key: key(manifest.id),
                expected_revision: expected,
                value: Some(value),
            }])
            .await?;
        if revisions.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid manifest acknowledgment".into(),
            ));
        }
        Ok(revisions[0])
    }
}
fn key(id: MigrationId) -> DocumentKey {
    DocumentKey::new("native-migration-inventory", id.to_string()).expect("bounded native identity")
}
