//! Bounded, optimistic record transactions. None values are versioned tombstones.
use serde::{Deserialize, Serialize};

mod snapshot;
mod summary;
pub use summary::{RecordSummary, SummaryCursor, SummaryPage, SummaryQuery, MAX_FIELD_BYTES, MAX_SUMMARY_BYTES};
pub use snapshot::{RecordSelector, SnapshotScope, MAX_SNAPSHOT_RECORDS};

pub const MAX_RECORDS: usize = 64;
pub const MAX_MUTATIONS: usize = 1024;
pub const MAX_VALUE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_BATCH_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_REVISION: u64 = i64::MAX as u64;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RecordKey {
    pub namespace: String,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionedRecord {
    pub key: RecordKey,
    pub revision: u64,
    pub value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordMutation {
    pub key: RecordKey,
    /// None requires that no row, including a tombstone, has ever existed.
    pub expected_revision: Option<u64>,
    pub value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordQuery {
    pub namespace: String,
    pub after: Option<String>,
    pub limit: u16,
}

impl RecordQuery {
    pub fn is_valid(&self) -> bool {
        !self.namespace.trim().is_empty()
            && self.namespace.len() <= 512
            && self.limit > 0
            && usize::from(self.limit) <= MAX_RECORDS
            && self
                .after
                .as_ref()
                .is_none_or(|key| !key.trim().is_empty() && key.len() <= 512)
    }

    pub fn accepts_page(&self, records: &[VersionedRecord], next: Option<&str>) -> bool {
        self.is_valid()
            && records.len() <= usize::from(self.limit)
            && records.iter().enumerate().all(|(i, r)| {
                r.key.namespace == self.namespace
                    && !r.key.key.trim().is_empty()
                    && r.key.key.len() <= 512
                    && r.revision > 0
                    && r.revision <= MAX_REVISION
                    && r.value.as_ref().is_some_and(|v| v.len() <= MAX_VALUE_BYTES)
                    && self.after.as_ref().is_none_or(|after| r.key.key > *after)
                    && (i == 0 || records[i - 1].key.key < r.key.key)
            })
            && records
                .iter()
                .map(|r| r.value.as_ref().map_or(0, String::len))
                .sum::<usize>()
                <= MAX_BATCH_BYTES
            && next.is_none_or(|next| records.last().is_some_and(|r| next == r.key.key))
    }
}

pub fn valid_keys(keys: &[RecordKey]) -> bool {
    valid_keys_with_limit(keys, MAX_RECORDS)
}

fn valid_keys_with_limit(keys: &[RecordKey], limit: usize) -> bool {
    let mut seen = std::collections::HashSet::new();
    !keys.is_empty()
        && keys.len() <= limit
        && keys.iter().all(|key| {
            [&key.namespace, &key.key]
                .iter()
                .all(|s| !s.trim().is_empty() && s.len() <= 512)
                && seen.insert(key)
        })
}

pub fn valid_mutations(mutations: &[RecordMutation]) -> bool {
    if mutations.is_empty() || mutations.len() > MAX_MUTATIONS {
        return false;
    }
    let keys: Vec<_> = mutations.iter().map(|m| m.key.clone()).collect();
    valid_keys_with_limit(&keys, MAX_MUTATIONS)
        && mutations.iter().all(|m| {
            m.expected_revision
                .is_none_or(|r| r > 0 && r < MAX_REVISION)
                && m.value.as_ref().is_none_or(|v| v.len() <= MAX_VALUE_BYTES)
        })
        && mutations
            .iter()
            .map(|m| m.value.as_ref().map_or(0, String::len))
            .sum::<usize>()
            <= MAX_BATCH_BYTES
}
