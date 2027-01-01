//! Native archives use the existing record engine; importing never executes a request.
use crate::{
    catalog::{Page, Versioned, WorkspaceCatalog},
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordQuery, RecordRevision, RecordStoreHandle, StoredRecord},
};
use rustman_domain::{history::HistoryEntry, ExecutionId, WorkspaceId};
use serde::{Deserialize, Serialize};

mod query;
mod deletion;
pub use deletion::{HistoryDeletePlan, HistoryDeleteResolution, HistoryDeleteScope, HistoryDeleteSummary};
pub use query::{HistoryFilter, HistoryPage, HistorySummary, HISTORY_PAGE_SIZE, HISTORY_PROTOCOLS};

const VERSION: u32 = 1;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u32,
    entry: HistoryEntry,
}

#[derive(Clone)]
pub struct HistoryRepository {
    workspace: WorkspaceId,
    store: RecordStoreHandle,
}
impl HistoryRepository {
    pub fn new(workspace: WorkspaceId, store: RecordStoreHandle) -> Self {
        Self { workspace, store }
    }

    pub async fn insert(&self, entry: &HistoryEntry) -> Result<RecordRevision, StorageError> {
        self.check(entry)?;
        WorkspaceCatalog::new(self.store.clone())
            .workspace(self.workspace)
            .await?;
        self.write(entry, None).await
    }

    pub async fn get(
        &self,
        id: ExecutionId,
    ) -> Result<Option<Versioned<HistoryEntry>>, StorageError> {
        let records = self.store.read(&[self.key(id)]).await?;
        let [record] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        record
            .as_ref()
            .filter(|r| r.value.is_some())
            .map(|r| self.decode(id, r))
            .transpose()
    }

    /// Keyset order is identity order, not timestamp order. Imported source order is retained in origin.
    pub async fn list(
        &self,
        after: Option<ExecutionId>,
        limit: u16,
    ) -> Result<Page<HistoryEntry>, StorageError> {
        if limit == 0 || limit > 64 {
            return Err(StorageError::InvalidInput("Invalid page size".into()));
        }
        let page = self
            .store
            .list(&RecordQuery {
                namespace: self.namespace(),
                after: after.map(|id| id.to_string()),
                limit,
            })
            .await?;
        let mut items = Vec::new();
        for (key, record) in page.records {
            if key.namespace() != self.namespace() {
                return Err(StorageError::InvalidDocument);
            }
            let id: ExecutionId =
                serde_json::from_value(serde_json::Value::String(key.key().into()))
                    .map_err(|_| StorageError::InvalidDocument)?;
            items.push(self.decode(id, &record)?);
        }
        Ok(Page {
            items,
            next: page.next,
        })
    }

    pub async fn set_starred(
        &self,
        id: ExecutionId,
        expected: RecordRevision,
        starred: bool,
    ) -> Result<RecordRevision, StorageError> {
        let mut entry = self.get(id).await?.ok_or(StorageError::NotFound)?;
        if entry.revision != expected {
            return Err(StorageError::Conflict);
        }
        entry.value.starred = starred;
        self.write(&entry.value, Some(expected)).await
    }

    pub async fn delete(
        &self,
        id: ExecutionId,
        expected: RecordRevision,
    ) -> Result<(), StorageError> {
        let current = self.get(id).await?.ok_or(StorageError::NotFound)?;
        if current.revision != expected {
            return Err(StorageError::Conflict);
        }
        let result = self
            .store
            .commit(&[RecordMutation {
                key: self.key(id),
                expected_revision: Some(expected),
                value: None,
            }])
            .await?;
        if result.len() != 1 {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }

    async fn write(
        &self,
        entry: &HistoryEntry,
        expected: Option<RecordRevision>,
    ) -> Result<RecordRevision, StorageError> {
        self.check(entry)?;
        let value = serde_json::to_string(&Envelope {
            version: VERSION,
            entry: entry.clone(),
        })
        .map_err(|_| StorageError::InvalidDocument)?;
        if value.len() > MAX_BYTES {
            return Err(StorageError::InvalidInput("Archive exceeds 4 MiB".into()));
        }
        let revisions = self
            .store
            .commit(&[RecordMutation {
                key: self.key(entry.id),
                expected_revision: expected,
                value: Some(value),
            }])
            .await?;
        let [revision] = revisions.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        Ok(*revision)
    }

    fn decode(
        &self,
        id: ExecutionId,
        record: &StoredRecord,
    ) -> Result<Versioned<HistoryEntry>, StorageError> {
        let value = record
            .value
            .as_deref()
            .ok_or(StorageError::InvalidDocument)?;
        if value.len() > MAX_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let document: Envelope =
            serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
        if document.version != VERSION
            || document.entry.id != id
            || document.entry.workspace_id != self.workspace
            || document.entry.validate_for_open().is_err()
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(Versioned {
            revision: record.revision,
            value: document.entry,
        })
    }
    fn check(&self, entry: &HistoryEntry) -> Result<(), StorageError> {
        if entry.workspace_id != self.workspace {
            return Err(StorageError::InvalidInput(
                "Archive belongs to another workspace".into(),
            ));
        }
        entry
            .validate()
            .map_err(|e| StorageError::InvalidInput(e.into()))
    }
    fn namespace(&self) -> String {
        format!("native-history/{}", self.workspace)
    }
    fn key(&self, id: ExecutionId) -> DocumentKey {
        DocumentKey::new(self.namespace(), id.to_string()).expect("bounded native identity")
    }
}

pub(crate) fn imported_history_mutation(
    entry: &HistoryEntry,
) -> Result<RecordMutation, StorageError> {
    entry
        .validate()
        .map_err(|error| StorageError::InvalidInput(error.into()))?;
    let value = serde_json::to_string(&Envelope {
        version: VERSION,
        entry: entry.clone(),
    })
    .map_err(|_| StorageError::InvalidDocument)?;
    if value.len() > MAX_BYTES {
        return Err(StorageError::InvalidInput("Archive exceeds 4 MiB".into()));
    }
    Ok(RecordMutation {
        key: DocumentKey::new(
            format!("native-history/{}", entry.workspace_id),
            entry.id.to_string(),
        )?,
        expected_revision: None,
        value: Some(value),
    })
}
