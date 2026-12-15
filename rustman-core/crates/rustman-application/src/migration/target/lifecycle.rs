use super::*;
use async_trait::async_trait;
use rustman_domain::StorageReservationId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedStoreReceipt {
    migration_id: MigrationId,
    reservation_id: StorageReservationId,
}

impl RetainedStoreReceipt {
    pub fn new(migration_id: MigrationId) -> Self {
        Self {
            migration_id,
            reservation_id: StorageReservationId::new(),
        }
    }

    pub fn migration_id(&self) -> MigrationId {
        self.migration_id
    }

    pub fn reservation_id(&self) -> StorageReservationId {
        self.reservation_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedPreparedTarget {
    pub store: RetainedStoreReceipt,
    pub target: TargetReceipt,
}

/// Owns one create-new target. Discard must affect only that isolated target.
#[async_trait]
pub trait DisposableTarget: Send {
    fn records(&self) -> RecordStoreHandle;
    async fn retain(self: Box<Self>) -> Result<RetainedStoreReceipt, StorageError>;
    async fn discard(self: Box<Self>) -> Result<(), StorageError>;
}

#[async_trait]
pub trait FreshTargetFactory: Send + Sync {
    async fn create_new(
        &self,
        migration_id: MigrationId,
    ) -> Result<Box<dyn DisposableTarget>, StorageError>;

    async fn reopen(
        &self,
        receipt: &RetainedStoreReceipt,
    ) -> Result<Box<dyn DisposableTarget>, StorageError> {
        let _ = receipt;
        Err(StorageError::Unavailable)
    }
}

pub type FreshTargetFactoryHandle = Arc<dyn FreshTargetFactory>;

/// A validated target that is still dormant. The only exposed lifecycle action is discard.
pub struct PreparedTarget {
    target: Option<Box<dyn DisposableTarget>>,
    receipt: TargetReceipt,
}

impl std::fmt::Debug for PreparedTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedTarget")
            .field("receipt", &self.receipt)
            .finish_non_exhaustive()
    }
}

impl PreparedTarget {
    pub fn receipt(&self) -> &TargetReceipt {
        &self.receipt
    }

    pub async fn discard(mut self) -> Result<(), StorageError> {
        self.target
            .take()
            .ok_or(StorageError::Unavailable)?
            .discard()
            .await
    }

    pub async fn retain(mut self) -> Result<RetainedPreparedTarget, StorageError> {
        let target = self.target.take().ok_or(StorageError::Unavailable)?;
        let store = target.retain().await?;
        Ok(RetainedPreparedTarget {
            store,
            target: self.receipt,
        })
    }
}

/// Opens a target only after exact mutations are prepared and discards it on every write failure.
pub struct ConversionTargetCoordinator {
    factory: FreshTargetFactoryHandle,
}

impl ConversionTargetCoordinator {
    pub fn new(factory: FreshTargetFactoryHandle) -> Self {
        Self { factory }
    }

    pub async fn prepare(
        &self,
        mutations: &TargetMutationSet,
    ) -> Result<PreparedTarget, StorageError> {
        let target = self.factory.create_new(mutations.migration_id).await?;
        match ConversionTargetWriter::new(target.records())
            .write(mutations)
            .await
        {
            Ok(receipt) => Ok(PreparedTarget {
                target: Some(target),
                receipt,
            }),
            Err(write_error) => match target.discard().await {
                Ok(()) => Err(write_error),
                Err(_) => Err(StorageError::Backend(
                    "Native target failed validation and its isolated directory could not be discarded"
                        .into(),
                )),
            },
        }
    }

    pub async fn reopen(
        &self,
        retained: &RetainedPreparedTarget,
        mutations: &TargetMutationSet,
    ) -> Result<PreparedTarget, StorageError> {
        if retained.store.migration_id() != mutations.migration_id
            || retained.target.migration_id != mutations.migration_id
            || retained.target.workspace_id != mutations.workspace_id
            || retained.target.records != mutations.record_count()
            || retained.target.encoded_bytes != mutations.encoded_bytes()
        {
            return Err(StorageError::InvalidDocument);
        }
        let target = self.factory.reopen(&retained.store).await?;
        match ConversionTargetWriter::new(target.records())
            .validate_existing(mutations, &retained.target)
            .await
        {
            Ok(()) => Ok(PreparedTarget {
                target: Some(target),
                receipt: retained.target.clone(),
            }),
            Err(error) => {
                let _ = target.retain().await;
                Err(error)
            }
        }
    }
}
