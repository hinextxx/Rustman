//! Maps application record contracts to the shared daemon protocol.
use crate::storage::TursoStorageClient;
use async_trait::async_trait;
use rustman_application::{
    documents::{DocumentKey, StorageError},
    records::{
        RecordMutation, RecordPage, RecordQuery, RecordRevision, RecordSelector, RecordSnapshot,
        RecordSnapshotScope, RecordStore, StoredRecord,
    },
};
use rustman_storage_api::{records as wire, StorageCommand, StorageResult};

fn key(value: &DocumentKey) -> wire::RecordKey {
    wire::RecordKey {
        namespace: value.namespace().into(),
        key: value.key().into(),
    }
}

fn snapshot_scope(scope: &RecordSnapshotScope) -> wire::SnapshotScope {
    wire::SnapshotScope {
        selectors: scope
            .selectors
            .iter()
            .map(|selector| match selector {
                RecordSelector::Namespace(namespace) => wire::RecordSelector::Namespace {
                    namespace: namespace.clone(),
                },
                RecordSelector::NamespacePrefix(prefix) => wire::RecordSelector::NamespacePrefix {
                    prefix: prefix.clone(),
                },
                RecordSelector::Key(value) => wire::RecordSelector::Key { key: key(value) },
            })
            .collect(),
    }
}

impl TursoStorageClient {
    pub(crate) async fn restore_snapshot(
        &self,
        payload: &rustman_application::workspace_backup::RestorePayload,
    ) -> Result<(), StorageError> {
        let scope = snapshot_scope(payload.scope());
        let records: Vec<_> = payload
            .snapshot()
            .records
            .iter()
            .map(|(value, r)| wire::VersionedRecord {
                key: key(value),
                revision: r.revision.value(),
                value: r.value.clone(),
            })
            .collect();
        if records.is_empty() || !scope.accepts_snapshot(&records) {
            return Err(StorageError::InvalidInput("Invalid restore payload".into()));
        }
        match self
            .request(StorageCommand::RestoreRecords { scope, records })
            .await?
        {
            StorageResult::Restored { .. } => Ok(()),
            _ => Err(StorageError::Protocol("Unexpected restore result".into())),
        }
    }
}

#[async_trait]
impl RecordStore for TursoStorageClient {
    async fn summaries(&self, query: &rustman_application::records::SummaryQuery) -> Result<rustman_application::records::SummaryPage, StorageError> {
        use rustman_application::records::{RecordSummary, SummaryCursor, SummaryPage};
        let query = wire::SummaryQuery {
            namespace: query.namespace.clone(), fields: query.fields.clone(), order_field: query.order_field.clone(),
            search_fields: query.search_fields.clone(), search: query.search.clone(), equals: query.equals.clone(),
            after: query.after.as_ref().map(|c| wire::SummaryCursor { order: c.order, key: c.key.clone() }), limit: query.limit,
        };
        if !query.is_valid() {
            return Err(StorageError::InvalidInput("Invalid summary query".into()));
        }
        match self.request(StorageCommand::SummarizeRecords { query }).await? {
            StorageResult::RecordSummaries { page } => Ok(SummaryPage {
                records: page.records.into_iter().map(|r| Ok(RecordSummary {
                    key: r.key, revision: r.revision.try_into()?, order: r.order, fields: r.fields,
                })).collect::<Result<_, StorageError>>()?,
                next: page.next.map(|c| SummaryCursor { order: c.order, key: c.key }), total: page.total,
            }),
            _ => Err(StorageError::Protocol("Unexpected record summary response".into())),
        }
    }
    async fn snapshot(&self, scope: &RecordSnapshotScope) -> Result<RecordSnapshot, StorageError> {
        let scope = snapshot_scope(scope);
        if !scope.is_valid() {
            return Err(StorageError::InvalidInput(
                "Invalid record snapshot scope".into(),
            ));
        }
        match self
            .request(StorageCommand::SnapshotRecords { scope })
            .await?
        {
            StorageResult::RecordSnapshot { records } => Ok(RecordSnapshot {
                records: records
                    .into_iter()
                    .map(|r| {
                        Ok((
                            DocumentKey::new(r.key.namespace, r.key.key)?,
                            StoredRecord {
                                revision: RecordRevision::try_from(r.revision)?,
                                value: r.value,
                            },
                        ))
                    })
                    .collect::<Result<_, StorageError>>()?,
            }),
            _ => Err(StorageError::Protocol(
                "Unexpected record snapshot response".into(),
            )),
        }
    }
    async fn list(&self, query: &RecordQuery) -> Result<RecordPage, StorageError> {
        let query = wire::RecordQuery {
            namespace: query.namespace.clone(),
            after: query.after.clone(),
            limit: query.limit,
        };
        if !query.is_valid() {
            return Err(StorageError::InvalidInput(
                "Invalid record page query".into(),
            ));
        }
        match self.request(StorageCommand::ListRecords { query }).await? {
            StorageResult::RecordPage { records, next } => Ok(RecordPage {
                records: records
                    .into_iter()
                    .map(|r| {
                        Ok((
                            DocumentKey::new(r.key.namespace, r.key.key)?,
                            StoredRecord {
                                revision: RecordRevision::try_from(r.revision)?,
                                value: r.value,
                            },
                        ))
                    })
                    .collect::<Result<_, StorageError>>()?,
                next,
            }),
            _ => Err(StorageError::Protocol(
                "Unexpected record page response".into(),
            )),
        }
    }
    async fn read(&self, keys: &[DocumentKey]) -> Result<Vec<Option<StoredRecord>>, StorageError> {
        let keys: Vec<_> = keys.iter().map(key).collect();
        if !wire::valid_keys(&keys) {
            return Err(StorageError::InvalidInput(
                "Invalid or oversized record read".into(),
            ));
        }
        match self.request(StorageCommand::ReadRecords { keys }).await? {
            StorageResult::Records { records } => records
                .into_iter()
                .map(|record| {
                    record
                        .map(|record| {
                            Ok(StoredRecord {
                                revision: RecordRevision::try_from(record.revision)?,
                                value: record.value,
                            })
                        })
                        .transpose()
                })
                .collect(),
            _ => Err(StorageError::Protocol(
                "Unexpected record read response".into(),
            )),
        }
    }
    async fn commit(
        &self,
        mutations: &[RecordMutation],
    ) -> Result<Vec<RecordRevision>, StorageError> {
        if mutations.is_empty()
            || mutations.len() > wire::MAX_MUTATIONS
            || mutations.iter().any(|m| {
                m.value
                    .as_ref()
                    .is_some_and(|v| v.len() > wire::MAX_VALUE_BYTES)
            })
        {
            return Err(StorageError::InvalidInput(
                "Invalid or oversized record transaction".into(),
            ));
        }
        let mutations: Vec<_> = mutations
            .iter()
            .map(|m| wire::RecordMutation {
                key: key(&m.key),
                expected_revision: m.expected_revision.map(RecordRevision::value),
                value: m.value.clone(),
            })
            .collect();
        if !wire::valid_mutations(&mutations) {
            return Err(StorageError::InvalidInput(
                "Invalid or oversized record transaction".into(),
            ));
        }
        match self
            .request(StorageCommand::CommitRecords { mutations })
            .await?
        {
            StorageResult::Committed { revisions } => revisions
                .into_iter()
                .map(RecordRevision::try_from)
                .collect(),
            StorageResult::Conflict => Err(StorageError::Conflict),
            _ => Err(StorageError::Protocol(
                "Unexpected record commit response".into(),
            )),
        }
    }
}
