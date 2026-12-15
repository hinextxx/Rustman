use crate::{
    catalog::{WorkspaceCatalog, workspace_mutation},
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordQuery, RecordRevision, RecordStoreHandle},
};
use rustman_domain::{CollectionId, WorkspaceId};
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct SavedNotes {
    pub revision: Option<RecordRevision>,
    pub text: String,
}
impl std::fmt::Debug for SavedNotes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedNotes")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    workspace: WorkspaceId,
    collection: CollectionId,
    text: String,
}

#[derive(Clone)]
pub struct CollectionNotesRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}
impl CollectionNotesRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }
    pub(crate) fn key(&self, id: CollectionId) -> DocumentKey {
        DocumentKey::new(
            format!("native-collection-notes/{}", self.workspace),
            id.to_string(),
        )
        .unwrap()
    }
    pub async fn load(&self, id: CollectionId) -> Result<SavedNotes, StorageError> {
        WorkspaceCatalog::new(self.records.clone())
            .collection(self.workspace, id)
            .await?;
        let rows = self.records.read(&[self.key(id)]).await?;
        let [record] = rows.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let revision = record.as_ref().map(|row| row.revision);
        let Some(value) = record.as_ref().and_then(|row| row.value.as_deref()) else {
            return Ok(SavedNotes {
                revision,
                text: String::new(),
            });
        };
        // JSON escaping can expand every accepted character to six bytes.
        if value.len() > super::MAX_NOTE_BYTES * 6 + 512 {
            return Err(StorageError::InvalidDocument);
        }
        let document: Document =
            serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
        if document.version != 1
            || document.workspace != self.workspace
            || document.collection != id
            || document.text.is_empty()
            || super::validate(&document.text).is_err()
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(SavedNotes {
            revision,
            text: document.text,
        })
    }
    pub async fn save(
        &self,
        id: CollectionId,
        expected: Option<RecordRevision>,
        text: String,
    ) -> Result<SavedNotes, StorageError> {
        super::validate(&text)?;
        let scope = WorkspaceCatalog::new(self.records.clone())
            .workspace(self.workspace)
            .await?;
        let current = self.load(id).await?;
        if current.revision != expected {
            return Err(StorageError::Conflict);
        }
        let versions = self
            .records
            .commit(&[
                workspace_mutation(&scope)?,
                self.mutation(id, expected, &text)?,
            ])
            .await?;
        let [_, revision] = versions.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        Ok(SavedNotes {
            revision: Some(*revision),
            text,
        })
    }
    pub(crate) fn mutation(
        &self,
        id: CollectionId,
        expected: Option<RecordRevision>,
        text: &str,
    ) -> Result<RecordMutation, StorageError> {
        super::validate(text)?;
        let value = if text.is_empty() {
            None
        } else {
            Some(
                serde_json::to_string(&Document {
                    version: 1,
                    workspace: self.workspace,
                    collection: id,
                    text: text.into(),
                })
                .map_err(|_| StorageError::InvalidDocument)?,
            )
        };
        Ok(RecordMutation {
            key: self.key(id),
            expected_revision: expected,
            value,
        })
    }
    pub(crate) async fn copy_mutation(
        &self,
        source: CollectionId,
        destination: CollectionId,
    ) -> Result<Option<RecordMutation>, StorageError> {
        let notes = self.load(source).await?;
        if notes.text.is_empty() {
            return Ok(None);
        }
        self.mutation(destination, None, &notes.text).map(Some)
    }
    pub(crate) async fn removal(
        &self,
        id: CollectionId,
    ) -> Result<Option<RecordMutation>, StorageError> {
        let notes = self.load(id).await?;
        if notes.text.is_empty() {
            return Ok(None);
        }
        self.mutation(id, notes.revision, "").map(Some)
    }
    pub(crate) async fn validate_all(&self) -> Result<(), StorageError> {
        let namespace = format!("native-collection-notes/{}", self.workspace);
        let mut after = None;
        let mut count = 0;
        loop {
            let page = self
                .records
                .list(&RecordQuery {
                    namespace: namespace.clone(),
                    after: after.clone(),
                    limit: 64,
                })
                .await?;
            for (key, _) in &page.records {
                count += 1;
                if count > 10_000 || key.namespace() != namespace {
                    return Err(StorageError::InvalidDocument);
                }
                let id = key
                    .key()
                    .parse()
                    .map_err(|_| StorageError::InvalidDocument)?;
                if self.key(id) != *key {
                    return Err(StorageError::InvalidDocument);
                }
                self.load(id).await?;
            }
            match page.next {
                Some(next) if after.as_ref().is_none_or(|old| next > *old) => after = Some(next),
                None => return Ok(()),
                _ => return Err(StorageError::InvalidDocument),
            }
        }
    }
}
