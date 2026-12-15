//! Frozen, bounded deletion plans. A lost acknowledgement is reconciled, not retried.
use super::{HistoryFilter, HistoryRepository};
use crate::{
    documents::StorageError,
    records::{RecordMutation, RecordRevision},
};
use rustman_domain::{ExecutionId, WorkspaceId};
use std::collections::HashSet;

const MAX_DELETE_ENTRIES: usize = 1024;
const MAX_REVIEW_ENTRIES: u64 = 10_000;

#[derive(Clone, Debug)]
pub enum HistoryDeleteScope {
    Selected(Vec<ExecutionId>),
    Filtered(HistoryFilter),
    All,
}

#[derive(Clone, Debug)]
pub struct HistoryDeleteSummary {
    pub scope: String,
    pub include_starred: bool,
    pub entries: usize,
    pub starred: usize,
    pub retained_starred: usize,
}

pub struct HistoryDeletePlan {
    workspace: WorkspaceId,
    mutations: Vec<RecordMutation>,
    summary: HistoryDeleteSummary,
}

impl HistoryDeletePlan {
    pub fn summary(&self) -> &HistoryDeleteSummary {
        &self.summary
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryDeleteResolution {
    Deleted,
    Unchanged,
    Changed,
}

impl HistoryRepository {
    pub async fn prepare_delete(
        &self,
        scope: HistoryDeleteScope,
        include_starred: bool,
    ) -> Result<HistoryDeletePlan, StorageError> {
        let label = match &scope {
            HistoryDeleteScope::Selected(_) => "Selected history entries".into(),
            HistoryDeleteScope::Filtered(filter) => format!(
                "Matching history: protocol {}, search {}, {}",
                filter.protocol.as_deref().unwrap_or("all"),
                if filter.search.is_empty() { "none" } else { &filter.search },
                if filter.starred_only { "starred only" } else { "any star state" }
            ),
            HistoryDeleteScope::All => "All history entries".into(),
        };
        let mut plan = HistoryDeletePlan {
            workspace: self.workspace,
            mutations: Vec::new(),
            summary: HistoryDeleteSummary {
                scope: label,
                include_starred,
                entries: 0,
                starred: 0,
                retained_starred: 0,
            },
        };
        let mut add = |id: ExecutionId,
                       revision: RecordRevision,
                       starred: bool|
         -> Result<(), StorageError> {
            if starred && !include_starred {
                plan.summary.retained_starred += 1;
                return Ok(());
            }
            if plan.mutations.len() == MAX_DELETE_ENTRIES || revision.value() == i64::MAX as u64 {
                return Err(StorageError::InvalidInput("History deletion exceeds the 1024-entry transaction limit or a record revision is exhausted. Narrow the filter or selection; nothing was deleted.".into()));
            }
            plan.summary.entries += 1;
            plan.summary.starred += usize::from(starred);
            plan.mutations.push(RecordMutation {
                key: self.key(id),
                expected_revision: Some(revision),
                value: None,
            });
            Ok(())
        };
        match scope {
            HistoryDeleteScope::Selected(ids) => {
                if ids.is_empty()
                    || ids.len() > MAX_DELETE_ENTRIES
                    || ids.iter().collect::<HashSet<_>>().len() != ids.len()
                {
                    return Err(StorageError::InvalidInput(
                        "Select 1 to 1024 distinct history entries".into(),
                    ));
                }
                for id in ids {
                    let entry = self.get(id).await?.ok_or(StorageError::NotFound)?;
                    add(id, entry.revision, entry.value.starred)?;
                }
            }
            scope => {
                let filter = match scope {
                    HistoryDeleteScope::Filtered(filter) => filter,
                    _ => HistoryFilter::default(),
                };
                let mut cursor = None;
                let mut seen = HashSet::new();
                loop {
                    let page = self.summaries(&filter, cursor).await?;
                    if page.total > MAX_REVIEW_ENTRIES || seen.len() > MAX_REVIEW_ENTRIES as usize {
                        return Err(StorageError::InvalidInput("History review exceeds 10000 matches. Narrow the filter; nothing was deleted.".into()));
                    }
                    for entry in page.items {
                        if !seen.insert(entry.id) {
                            return Err(StorageError::Conflict);
                        }
                        add(entry.id, entry.revision, entry.starred)?;
                    }
                    cursor = page.next;
                    if cursor.is_none() {
                        break;
                    }
                }
            }
        }
        Ok(plan)
    }

    pub async fn apply_delete(&self, plan: &HistoryDeletePlan) -> Result<(), StorageError> {
        if plan.workspace != self.workspace {
            return Err(StorageError::Conflict);
        }
        if plan.mutations.is_empty() {
            return Ok(());
        }
        let revisions = self.store.commit(&plan.mutations).await?;
        if revisions.len() != plan.mutations.len() {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }

    pub async fn reconcile_delete(
        &self,
        plan: &HistoryDeletePlan,
    ) -> Result<HistoryDeleteResolution, StorageError> {
        if plan.workspace != self.workspace {
            return Err(StorageError::Conflict);
        }
        let mut deleted = true;
        let mut unchanged = true;
        for chunk in plan.mutations.chunks(64) {
            let records = self
                .store
                .read(&chunk.iter().map(|m| m.key.clone()).collect::<Vec<_>>())
                .await?;
            if records.len() != chunk.len() {
                return Err(StorageError::InvalidDocument);
            }
            for (record, mutation) in records.iter().zip(chunk) {
                deleted &= record.as_ref().is_some_and(|r| {
                    r.value.is_none()
                        && Some(r.revision.value())
                            == mutation.expected_revision.map(|v| v.value() + 1)
                });
                unchanged &= record.as_ref().is_some_and(|r| {
                    r.value.is_some() && Some(r.revision) == mutation.expected_revision
                });
            }
        }
        Ok(if deleted {
            HistoryDeleteResolution::Deleted
        } else if unchanged {
            HistoryDeleteResolution::Unchanged
        } else {
            HistoryDeleteResolution::Changed
        })
    }
}
