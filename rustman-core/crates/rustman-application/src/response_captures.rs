//! Immutable body records with an atomic bounded metadata index; no automatic capture.
use crate::{
    catalog::{WorkspaceCatalog, workspace_mutation},
    documents::{DocumentKey, StorageError},
    domain::{
        CaptureId, WorkspaceId,
        response_capture::{CaptureMetadata, CaptureSource, ResponseCapture},
    },
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod exchange;
pub use exchange::{comparison_baseline, decode_capture_file, encode_capture_file};

pub const MAX_CAPTURES: usize = 128;
pub const MAX_DOCUMENT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_WORKSPACE_BYTES: usize = 32 * 1024 * 1024;
const MAX_INDEX_BYTES: usize = 128 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureSummary {
    pub id: CaptureId,
    pub name: String,
    pub source: CaptureSource,
    pub status: u16,
    pub captured_at_ms: u64,
    pub body_bytes: usize,
    pub stored_bytes: usize,
    digest: String,
}
impl std::fmt::Debug for CaptureSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaptureSummary")
            .field("id", &self.id)
            .field("body_bytes", &self.body_bytes)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default)]
pub struct CaptureIndex {
    pub revision: Option<RecordRevision>,
    pub entries: Vec<CaptureSummary>,
}
impl CaptureIndex {
    pub fn stored_bytes(&self) -> usize {
        self.entries.iter().map(|entry| entry.stored_bytes).sum()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexDocument {
    version: u32,
    workspace: WorkspaceId,
    entries: Vec<CaptureSummary>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BodyDocument {
    version: u32,
    metadata: CaptureMetadata,
    body_base64: String,
}

#[derive(Clone)]
pub struct ResponseCaptureRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}

fn invalid(message: &str) -> StorageError {
    StorageError::InvalidInput(message.into())
}
fn encode(value: &impl Serialize) -> Result<String, StorageError> {
    serde_json::to_string(value).map_err(|_| StorageError::InvalidDocument)
}
fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

impl ResponseCaptureRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }

    pub async fn delete(
        &self,
        expected: RecordRevision,
        id: CaptureId,
    ) -> Result<CaptureIndex, StorageError> {
        let scope = WorkspaceCatalog::new(self.records.clone())
            .workspace(self.workspace)
            .await?;
        let mut index = self.list().await?;
        if index.revision != Some(expected) {
            return Err(StorageError::Conflict);
        }
        if !index.entries.iter().any(|entry| entry.id == id) {
            return Err(StorageError::NotFound);
        }
        self.get(id).await?;
        let records = self.records.read(&[self.body_key(id)]).await?;
        let [Some(body)] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        index.entries.retain(|entry| entry.id != id);
        let value = encode(&IndexDocument {
            version: 1,
            workspace: self.workspace,
            entries: index.entries.clone(),
        })?;
        let revisions = self
            .records
            .commit(&[
                RecordMutation {
                    key: self.body_key(id),
                    expected_revision: Some(body.revision),
                    value: None,
                },
                RecordMutation {
                    key: self.index_key(),
                    expected_revision: Some(expected),
                    value: Some(value),
                },
                workspace_mutation(&scope)?,
            ])
            .await?;
        if revisions.len() != 3 {
            return Err(StorageError::Protocol(
                "Deletion acknowledgement unavailable; reload before any further action".into(),
            ));
        }
        index.revision = Some(revisions[1]);
        Ok(index)
    }
    fn index_key(&self) -> DocumentKey {
        DocumentKey::new("native-response-capture-index", self.workspace.to_string()).unwrap()
    }
    fn body_key(&self, id: CaptureId) -> DocumentKey {
        DocumentKey::new(
            format!("native-response-capture/{}", self.workspace),
            id.to_string(),
        )
        .unwrap()
    }

    pub async fn list(&self) -> Result<CaptureIndex, StorageError> {
        WorkspaceCatalog::new(self.records.clone())
            .workspace(self.workspace)
            .await?;
        let records = self.records.read(&[self.index_key()]).await?;
        let [record] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let Some(record) = record else {
            return Ok(CaptureIndex::default());
        };
        let value = record.value.as_ref().ok_or(StorageError::InvalidDocument)?;
        if value.len() > MAX_INDEX_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let doc: IndexDocument =
            serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
        if doc.version != 1 || doc.workspace != self.workspace || doc.entries.len() > MAX_CAPTURES {
            return Err(StorageError::InvalidDocument);
        }
        let mut ids = std::collections::HashSet::new();
        let mut bytes = 0usize;
        for entry in &doc.entries {
            if !ids.insert(entry.id)
                || entry.name.trim().is_empty()
                || entry.name.len() > 128
                || entry.name.chars().any(char::is_control)
                || !(100..=599).contains(&entry.status)
                || entry.body_bytes > crate::domain::response_capture::MAX_BODY_BYTES
                || entry.stored_bytes == 0
                || entry.stored_bytes > MAX_DOCUMENT_BYTES
                || entry.captured_at_ms == 0
                || entry.captured_at_ms > i64::MAX as u64
                || entry.digest.len() != 64
                || !entry.digest.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(StorageError::InvalidDocument);
            }
            bytes = bytes
                .checked_add(entry.stored_bytes)
                .ok_or(StorageError::InvalidDocument)?;
        }
        if bytes > MAX_WORKSPACE_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        Ok(CaptureIndex {
            revision: Some(record.revision),
            entries: doc.entries,
        })
    }

    pub async fn get(&self, id: CaptureId) -> Result<ResponseCapture, StorageError> {
        let index = self.list().await?;
        let summary = index
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or(StorageError::NotFound)?;
        let records = self.records.read(&[self.body_key(id)]).await?;
        let [Some(record)] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let value = record.value.as_ref().ok_or(StorageError::InvalidDocument)?;
        if value.len() != summary.stored_bytes || digest(value) != summary.digest {
            return Err(StorageError::InvalidDocument);
        }
        let doc: BodyDocument =
            serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
        if doc.version != 1 || doc.metadata.workspace != self.workspace || doc.metadata.id != id {
            return Err(StorageError::InvalidDocument);
        }
        let body = STANDARD
            .decode(&doc.body_base64)
            .map_err(|_| StorageError::InvalidDocument)?;
        let capture = ResponseCapture {
            metadata: doc.metadata,
            body,
        };
        capture
            .validate()
            .map_err(|_| StorageError::InvalidDocument)?;
        if self.summary(&capture, value) != *summary {
            return Err(StorageError::InvalidDocument);
        }
        Ok(capture)
    }

    fn summary(&self, capture: &ResponseCapture, value: &str) -> CaptureSummary {
        let m = &capture.metadata;
        CaptureSummary {
            id: m.id,
            name: m.name.clone(),
            source: m.source,
            status: m.status,
            captured_at_ms: m.captured_at_ms,
            body_bytes: capture.body.len(),
            stored_bytes: value.len(),
            digest: digest(value),
        }
    }

    pub async fn save(
        &self,
        expected: Option<RecordRevision>,
        capture: &ResponseCapture,
    ) -> Result<CaptureIndex, StorageError> {
        capture.validate().map_err(invalid)?;
        if capture.metadata.workspace != self.workspace {
            return Err(invalid("Capture belongs to another workspace"));
        }
        let scope = WorkspaceCatalog::new(self.records.clone())
            .workspace(self.workspace)
            .await?;
        let mut index = self.list().await?;
        if index.revision != expected {
            return Err(StorageError::Conflict);
        }
        if index
            .entries
            .iter()
            .any(|entry| entry.id == capture.metadata.id)
        {
            return Err(invalid(
                "Capture is already saved; immutable captures cannot be overwritten",
            ));
        }
        if index.entries.len() == MAX_CAPTURES {
            return Err(invalid(
                "Workspace capture limit reached (128); explicitly remove old captures first",
            ));
        }
        let value = encode(&BodyDocument {
            version: 1,
            metadata: capture.metadata.clone(),
            body_base64: STANDARD.encode(&capture.body),
        })?;
        if value.len() > MAX_DOCUMENT_BYTES
            || index.stored_bytes() + value.len() > MAX_WORKSPACE_BYTES
        {
            return Err(invalid(
                "Capture storage limit exceeded: 2 MiB per document and 32 MiB per workspace",
            ));
        }
        index.entries.push(self.summary(capture, &value));
        let index_value = encode(&IndexDocument {
            version: 1,
            workspace: self.workspace,
            entries: index.entries.clone(),
        })?;
        if index_value.len() > MAX_INDEX_BYTES {
            return Err(invalid("Capture metadata index exceeds 128 KiB"));
        }
        let revisions = self
            .records
            .commit(&[
                RecordMutation {
                    key: self.body_key(capture.metadata.id),
                    expected_revision: None,
                    value: Some(value),
                },
                RecordMutation {
                    key: self.index_key(),
                    expected_revision: expected,
                    value: Some(index_value),
                },
                workspace_mutation(&scope)?,
            ])
            .await?;
        if revisions.len() != 3 {
            return Err(StorageError::Protocol(
                "Capture acknowledgement unavailable; reload to reconcile".into(),
            ));
        }
        index.revision = Some(*revisions.get(1).ok_or_else(|| {
            StorageError::Protocol(
                "Capture acknowledgement unavailable; reload to reconcile".into(),
            )
        })?);
        Ok(index)
    }
}
