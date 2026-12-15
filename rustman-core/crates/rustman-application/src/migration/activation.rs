//! Durable native-store selection with explicit rollback states and optimistic concurrency.
use super::{BackupReceipt, RetainedPreparedTarget, RetainedStoreReceipt};
use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use rustman_domain::MigrationId;
use serde::{Deserialize, Serialize};

const ACTIVATION_VERSION: u32 = 1;
const MAX_ACTIVATION_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedBackup {
    pub store: RetainedStoreReceipt,
    pub backup: BackupReceipt,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivationCandidate {
    pub migration_id: MigrationId,
    pub backup: RetainedBackup,
    pub target: RetainedPreparedTarget,
}

impl ActivationCandidate {
    pub fn validate(&self) -> Result<(), StorageError> {
        if self.migration_id != self.backup.store.migration_id()
            || self.migration_id != self.backup.backup.migration_id
            || self.migration_id != self.target.store.migration_id()
            || self.migration_id != self.target.target.migration_id
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreSelection {
    Legacy,
    Native,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "candidate", rename_all = "snake_case")]
pub enum ActivationState {
    Prepared(ActivationCandidate),
    Active(ActivationCandidate),
    RollbackPending(ActivationCandidate),
    RolledBack(ActivationCandidate),
}

impl ActivationState {
    pub fn candidate(&self) -> &ActivationCandidate {
        match self {
            Self::Prepared(candidate)
            | Self::Active(candidate)
            | Self::RollbackPending(candidate)
            | Self::RolledBack(candidate) => candidate,
        }
    }

    pub fn selection(&self) -> StoreSelection {
        match self {
            Self::Active(_) => StoreSelection::Native,
            Self::Prepared(_) | Self::RollbackPending(_) | Self::RolledBack(_) => {
                StoreSelection::Legacy
            }
        }
    }

    fn validate(&self) -> Result<(), StorageError> {
        self.candidate().validate()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationReceipt {
    pub revision: RecordRevision,
    pub state: ActivationState,
}

pub struct ActivationRepository {
    records: RecordStoreHandle,
}

impl ActivationRepository {
    pub fn new(records: RecordStoreHandle) -> Self {
        Self { records }
    }

    pub async fn load(&self) -> Result<Option<ActivationReceipt>, StorageError> {
        let mut records = self.records.read(&[activation_key()]).await?;
        if records.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid activation record response".into(),
            ));
        }
        let Some(record) = records.pop().flatten() else {
            return Ok(None);
        };
        let Some(value) = record.value else {
            return Err(StorageError::InvalidDocument);
        };
        if value.len() > MAX_ACTIVATION_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let document: ActivationDocument =
            serde_json::from_str(&value).map_err(|_| StorageError::InvalidDocument)?;
        if document.version != ACTIVATION_VERSION {
            return Err(StorageError::InvalidDocument);
        }
        document.state.validate()?;
        Ok(Some(ActivationReceipt {
            revision: record.revision,
            state: document.state,
        }))
    }

    pub async fn register(
        &self,
        candidate: ActivationCandidate,
    ) -> Result<ActivationReceipt, StorageError> {
        candidate.validate()?;
        if self.load().await?.is_some() {
            return Err(StorageError::Conflict);
        }
        self.store(None, ActivationState::Prepared(candidate)).await
    }

    pub async fn activate(
        &self,
        expected: RecordRevision,
    ) -> Result<ActivationReceipt, StorageError> {
        let current = self.required(expected).await?;
        let ActivationState::Prepared(candidate) = current.state else {
            return Err(StorageError::Conflict);
        };
        self.store(Some(expected), ActivationState::Active(candidate))
            .await
    }

    pub async fn begin_rollback(
        &self,
        expected: RecordRevision,
    ) -> Result<ActivationReceipt, StorageError> {
        let current = self.required(expected).await?;
        let ActivationState::Active(candidate) = current.state else {
            return Err(StorageError::Conflict);
        };
        self.store(Some(expected), ActivationState::RollbackPending(candidate))
            .await
    }

    pub async fn complete_rollback(
        &self,
        expected: RecordRevision,
    ) -> Result<ActivationReceipt, StorageError> {
        let current = self.required(expected).await?;
        let ActivationState::RollbackPending(candidate) = current.state else {
            return Err(StorageError::Conflict);
        };
        self.store(Some(expected), ActivationState::RolledBack(candidate))
            .await
    }

    async fn required(&self, expected: RecordRevision) -> Result<ActivationReceipt, StorageError> {
        let current = self.load().await?.ok_or(StorageError::NotFound)?;
        if current.revision != expected {
            return Err(StorageError::Conflict);
        }
        Ok(current)
    }

    async fn store(
        &self,
        expected_revision: Option<RecordRevision>,
        state: ActivationState,
    ) -> Result<ActivationReceipt, StorageError> {
        state.validate()?;
        let document = ActivationDocument {
            version: ACTIVATION_VERSION,
            state: state.clone(),
        };
        let value = serde_json::to_string(&document).map_err(|_| StorageError::InvalidDocument)?;
        if value.len() > MAX_ACTIVATION_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let revisions = self
            .records
            .commit(&[RecordMutation {
                key: activation_key(),
                expected_revision,
                value: Some(value),
            }])
            .await?;
        if revisions.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid activation acknowledgment".into(),
            ));
        }
        Ok(ActivationReceipt {
            revision: revisions[0],
            state,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivationDocument {
    version: u32,
    state: ActivationState,
}

fn activation_key() -> DocumentKey {
    DocumentKey::new("native-activation", "selection").expect("static activation key")
}
