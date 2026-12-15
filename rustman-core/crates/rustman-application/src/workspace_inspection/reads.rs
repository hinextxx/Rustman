//! A write barrier and independent loading budget, not the 8 MiB archive capture policy.
use crate::{
    documents::{DocumentKey, StorageError},
    records::{
        RecordMutation, RecordPage, RecordQuery, RecordRevision, RecordStore, RecordStoreHandle,
        StoredRecord,
    },
};
use async_trait::async_trait;
use std::{collections::HashMap, sync::Mutex};

const MAX_RECORDS: usize = 40_000;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_CALLS: usize = 100_000;

#[derive(Default)]
struct ReadBudget {
    seen: HashMap<DocumentKey, Option<RecordRevision>>,
    bytes: usize,
    calls: usize,
}

pub(super) struct InspectionReads {
    inner: RecordStoreHandle,
    budget: Mutex<ReadBudget>,
}

impl InspectionReads {
    pub(super) fn new(inner: RecordStoreHandle) -> Self {
        Self {
            inner,
            budget: Mutex::default(),
        }
    }

    fn admit(&self) -> Result<(), StorageError> {
        let mut budget = self.budget.lock().map_err(|_| StorageError::Unavailable)?;
        if budget.calls >= MAX_CALLS {
            return Err(over_budget());
        }
        budget.calls += 1;
        Ok(())
    }

    fn observe(
        &self,
        key: &DocumentKey,
        record: Option<&StoredRecord>,
    ) -> Result<(), StorageError> {
        let mut budget = self.budget.lock().map_err(|_| StorageError::Unavailable)?;
        let revision = record.map(|record| record.revision);
        if let Some(previous) = budget.seen.get(key) {
            return if *previous == revision {
                Ok(())
            } else {
                Err(StorageError::Conflict)
            };
        }
        let bytes = key.namespace().len()
            + key.key().len()
            + record
                .and_then(|record| record.value.as_ref())
                .map_or(0, String::len);
        if budget.seen.len() >= MAX_RECORDS || bytes > MAX_BYTES.saturating_sub(budget.bytes) {
            return Err(over_budget());
        }
        budget.bytes += bytes;
        budget.seen.insert(key.clone(), revision);
        Ok(())
    }

    /// Detect live catalog records unreachable from the typed projection. Do not silently
    /// hide an orphan collection or request location as the normal loader might do.
    pub(super) async fn audit_namespace(&self, namespace: String) -> Result<(), StorageError> {
        let mut after = None;
        loop {
            self.admit()?;
            let query = RecordQuery {
                namespace: namespace.clone(),
                after,
                limit: 64,
            };
            let page = self.inner.list(&query).await?;
            validate_page(&query, &page)?;
            {
                let budget = self.budget.lock().map_err(|_| StorageError::Unavailable)?;
                for (key, record) in &page.records {
                    if budget.seen.get(key) != Some(&Some(record.revision)) {
                        return Err(StorageError::InvalidDocument);
                    }
                }
            }
            let Some(next) = page.next else { return Ok(()) };
            after = Some(next);
        }
    }
}

fn over_budget() -> StorageError {
    StorageError::InvalidInput("Workspace inspection exceeds its bounded loading budget".into())
}

fn validate_page(query: &RecordQuery, page: &RecordPage) -> Result<(), StorageError> {
    if page.records.len() > usize::from(query.limit) {
        return Err(StorageError::InvalidDocument);
    }
    let mut previous = query.after.as_deref();
    for (key, record) in &page.records {
        if key.namespace() != query.namespace
            || record.value.is_none()
            || previous.is_some_and(|previous| key.key() <= previous)
        {
            return Err(StorageError::InvalidDocument);
        }
        previous = Some(key.key());
    }
    if page
        .next
        .as_ref()
        .is_some_and(|next| page.records.last().is_none_or(|(key, _)| key.key() != next))
    {
        return Err(StorageError::InvalidDocument);
    }
    Ok(())
}

#[async_trait]
impl RecordStore for InspectionReads {
    async fn list(&self, query: &RecordQuery) -> Result<RecordPage, StorageError> {
        if !(1..=64).contains(&query.limit) {
            return Err(StorageError::InvalidDocument);
        }
        self.admit()?;
        let page = self.inner.list(query).await?;
        validate_page(query, &page)?;
        for (key, record) in &page.records {
            self.observe(key, Some(record))?;
        }
        Ok(page)
    }

    async fn read(&self, keys: &[DocumentKey]) -> Result<Vec<Option<StoredRecord>>, StorageError> {
        if keys.is_empty() || keys.len() > 64 {
            return Err(StorageError::InvalidDocument);
        }
        self.admit()?;
        let records = self.inner.read(keys).await?;
        if records.len() != keys.len() {
            return Err(StorageError::InvalidDocument);
        }
        for (key, record) in keys.iter().zip(&records) {
            self.observe(key, record.as_ref())?;
        }
        Ok(records)
    }

    async fn commit(
        &self,
        _mutations: &[RecordMutation],
    ) -> Result<Vec<RecordRevision>, StorageError> {
        Err(StorageError::InvalidInput(
            "Workspace inspection cannot write records".into(),
        ))
    }
}
