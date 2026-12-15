//! A bounded immutable repository view, not a persistence fallback.
use super::{inventory, CaptureOptions};
use crate::{
    documents::{DocumentKey, StorageError},
    domain::WorkspaceId,
    records::{
        RecordMutation, RecordPage, RecordQuery, RecordRevision, RecordSnapshot, RecordStore,
        StoredRecord,
    },
};
use std::{collections::HashSet, sync::Mutex};

pub(super) const MAX_RECORDS: usize = 4096;
pub(super) const MAX_VALUE_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;

pub(super) struct CapturedRecords {
    rows: Vec<(DocumentKey, StoredRecord)>,
    bytes: usize,
    visited: Mutex<HashSet<DocumentKey>>,
}

impl CapturedRecords {
    pub(super) fn new(
        snapshot: RecordSnapshot,
        workspace: WorkspaceId,
        options: CaptureOptions,
    ) -> Result<Self, StorageError> {
        let scope = inventory::scope(workspace, options)?;
        let rows = snapshot.records;
        if rows.is_empty() || rows.len() > MAX_RECORDS {
            return Err(StorageError::InvalidDocument);
        }
        let mut bytes = 0;
        for (i, (key, record)) in rows.iter().enumerate() {
            let value = record.value.as_ref().ok_or(StorageError::InvalidDocument)?;
            if !inventory::includes(&scope, key)
                || value.len() > MAX_VALUE_BYTES
                || (i > 0 && identity(&rows[i - 1].0) >= identity(key))
            {
                return Err(StorageError::InvalidDocument);
            }
            bytes += key.namespace().len() + key.key().len() + value.len();
            if bytes > MAX_CAPTURE_BYTES {
                return Err(StorageError::InvalidDocument);
            }
        }
        Ok(Self {
            rows,
            bytes,
            visited: Mutex::default(),
        })
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }
    pub(super) fn rows(&self) -> &[(DocumentKey, StoredRecord)] {
        &self.rows
    }
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
    pub(super) fn all_visited(&self) -> Result<bool, StorageError> {
        Ok(self
            .visited
            .lock()
            .map_err(|_| StorageError::Unavailable)?
            .len()
            == self.rows.len())
    }
}

fn identity(key: &DocumentKey) -> (&str, &str) {
    (key.namespace(), key.key())
}

#[async_trait::async_trait]
impl RecordStore for CapturedRecords {
    async fn list(&self, query: &RecordQuery) -> Result<RecordPage, StorageError> {
        if !(1..=64).contains(&query.limit) {
            return Err(StorageError::InvalidInput(
                "Invalid snapshot page limit".into(),
            ));
        }
        let mut matching = self.rows.iter().filter(|(key, _)| {
            key.namespace() == query.namespace
                && query
                    .after
                    .as_ref()
                    .is_none_or(|after| key.key() > after.as_str())
        });
        let records: Vec<_> = matching
            .by_ref()
            .take(usize::from(query.limit))
            .cloned()
            .collect();
        let next = matching
            .next()
            .and_then(|_| records.last().map(|(key, _)| key.key().to_owned()));
        let mut visited = self.visited.lock().map_err(|_| StorageError::Unavailable)?;
        visited.extend(records.iter().map(|(key, _)| key.clone()));
        Ok(RecordPage { records, next })
    }

    async fn read(&self, keys: &[DocumentKey]) -> Result<Vec<Option<StoredRecord>>, StorageError> {
        if keys.is_empty() || keys.len() > 64 {
            return Err(StorageError::InvalidInput(
                "Invalid snapshot read count".into(),
            ));
        }
        let mut visited = self.visited.lock().map_err(|_| StorageError::Unavailable)?;
        Ok(keys
            .iter()
            .map(|key| {
                self.rows
                    .binary_search_by(|(candidate, _)| identity(candidate).cmp(&identity(key)))
                    .ok()
                    .map(|index| {
                        visited.insert(key.clone());
                        self.rows[index].1.clone()
                    })
            })
            .collect())
    }

    async fn commit(&self, _: &[RecordMutation]) -> Result<Vec<RecordRevision>, StorageError> {
        Err(StorageError::InvalidInput(
            "Workspace captures are read-only".into(),
        ))
    }
}
