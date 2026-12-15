//! Read-only logical snapshots. These are not redacted portable archives.
use super::{RecordKey, VersionedRecord, MAX_BATCH_BYTES, MAX_REVISION, MAX_VALUE_BYTES};
use serde::{Deserialize, Serialize};

pub const MAX_SNAPSHOT_RECORDS: usize = 4096;
const MAX_SELECTORS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecordSelector {
    Namespace { namespace: String },
    NamespacePrefix { prefix: String },
    Key { key: RecordKey },
}

impl RecordSelector {
    fn is_valid(&self) -> bool {
        let valid = |s: &str| !s.trim().is_empty() && s.len() <= 512;
        match self {
            Self::Namespace { namespace } => valid(namespace),
            Self::NamespacePrefix { prefix } => valid(prefix),
            Self::Key { key } => valid(&key.namespace) && valid(&key.key),
        }
    }

    pub fn includes(&self, key: &RecordKey) -> bool {
        match self {
            Self::Namespace { namespace } => namespace == &key.namespace,
            Self::NamespacePrefix { prefix } => key.namespace.starts_with(prefix),
            Self::Key { key: expected } => expected == key,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotScope {
    pub selectors: Vec<RecordSelector>,
}

impl SnapshotScope {
    pub fn is_valid(&self) -> bool {
        !self.selectors.is_empty()
            && self.selectors.len() <= MAX_SELECTORS
            && self.selectors.iter().all(RecordSelector::is_valid)
    }

    pub fn accepts_snapshot(&self, records: &[VersionedRecord]) -> bool {
        self.is_valid()
            && records.len() <= MAX_SNAPSHOT_RECORDS
            && records.iter().enumerate().all(|(i, row)| {
                row.revision > 0
                    && row.revision <= MAX_REVISION
                    && !row.key.namespace.trim().is_empty()
                    && row.key.namespace.len() <= 512
                    && !row.key.key.trim().is_empty()
                    && row.key.key.len() <= 512
                    && row
                        .value
                        .as_ref()
                        .is_some_and(|v| v.len() <= MAX_VALUE_BYTES)
                    && self.selectors.iter().any(|s| s.includes(&row.key))
                    && (i == 0
                        || (&records[i - 1].key.namespace, &records[i - 1].key.key)
                            < (&row.key.namespace, &row.key.key))
            })
            && records.iter().map(snapshot_record_bytes).sum::<usize>() <= MAX_BATCH_BYTES
    }
}

pub(super) fn snapshot_record_bytes(row: &VersionedRecord) -> usize {
    row.key.namespace.len() + row.key.key.len() + row.value.as_ref().map_or(0, String::len)
}
