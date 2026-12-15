//! Atomic optimistic records, separate from the legacy last-write-wins document port.
use crate::documents::{DocumentKey, StorageError};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod summary;
pub use summary::{RecordSummary, SummaryCursor, SummaryPage, SummaryQuery};

pub type RecordStoreHandle = Arc<dyn RecordStore>;

#[derive(Clone)]
pub struct RecordQuery {
    pub namespace: String,
    /// Exclusive key cursor in binary UTF-8 order, scoped to this namespace.
    pub after: Option<String>,
    /// Requested upper bound (1 to 64); the byte budget may produce a shorter page.
    pub limit: u16,
}

pub struct RecordPage {
    pub records: Vec<(DocumentKey, StoredRecord)>,
    /// Last delivered key when more records remain; None ends this traversal.
    pub next: Option<String>,
}

#[derive(Clone)]
pub enum RecordSelector {
    Namespace(String),
    NamespacePrefix(String),
    Key(DocumentKey),
}

#[derive(Clone)]
pub struct RecordSnapshotScope {
    pub selectors: Vec<RecordSelector>,
}

/// One consistent, complete, bounded set of live records. No continuation cursor.
/// Values are not redacted; this is an internal input to archive policy.
pub struct RecordSnapshot {
    pub records: Vec<(DocumentKey, StoredRecord)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct RecordRevision(u64);

impl RecordRevision {
    pub fn value(self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for RecordRevision {
    type Error = StorageError;
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        if value == 0 || value > i64::MAX as u64 {
            return Err(StorageError::InvalidInput("Invalid record revision".into()));
        }
        Ok(Self(value))
    }
}
impl From<RecordRevision> for u64 {
    fn from(value: RecordRevision) -> Self {
        value.0
    }
}

#[derive(Clone)]
pub struct StoredRecord {
    pub revision: RecordRevision,
    pub value: Option<String>,
}

#[derive(Clone)]
pub struct RecordMutation {
    pub key: DocumentKey,
    pub expected_revision: Option<RecordRevision>,
    /// None retires the value but keeps the revision, preventing ABA races.
    pub value: Option<String>,
}

#[async_trait]
pub trait RecordStore: Send + Sync {
    /// A scalar-only, descending integer/key view. Owners must not emulate this by loading blobs.
    async fn summaries(&self, _query: &SummaryQuery) -> Result<SummaryPage, StorageError> {
        Err(StorageError::InvalidInput("Record summary queries are unavailable".into()))
    }
    /// Owners without snapshot support fail closed instead of approximating with list pages.
    async fn snapshot(&self, _scope: &RecordSnapshotScope) -> Result<RecordSnapshot, StorageError> {
        Err(StorageError::InvalidInput(
            "Consistent snapshots are unavailable for this storage owner".into(),
        ))
    }
    /// Bounded keyset pagination over live rows. Pages do not share a long-lived transaction.
    async fn list(&self, query: &RecordQuery) -> Result<RecordPage, StorageError>;
    /// One consistent snapshot, in key order. Missing and tombstoned records are distinct.
    async fn read(&self, keys: &[DocumentKey]) -> Result<Vec<Option<StoredRecord>>, StorageError>;
    /// Every expectation and mutation succeeds atomically, or none is applied.
    /// A lost acknowledgment is uncertain; callers must reload rather than blindly retry.
    async fn commit(
        &self,
        mutations: &[RecordMutation],
    ) -> Result<Vec<RecordRevision>, StorageError>;
}
