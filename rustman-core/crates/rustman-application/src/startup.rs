//! Fail-closed selection of the native desktop workspace and its owning store.
use crate::{
    catalog::WorkspaceCatalog,
    documents::StorageError,
    installation::NativeInstallationRepository,
    migration::{
        ActivationReceipt, ActivationRepository, ActivationState, DisposableTarget,
        FreshTargetFactoryHandle, QuiescentSourceHandle, RetainedStoreReceipt, SourceBundle,
        SourceDocument, SourceFingerprint,
    },
    records::RecordStoreHandle,
};
use rustman_domain::WorkspaceId;

pub struct NativeStartupSelector {
    source_records: RecordStoreHandle,
    source_capture: QuiescentSourceHandle,
    targets: FreshTargetFactoryHandle,
}

impl NativeStartupSelector {
    pub fn new(
        source_records: RecordStoreHandle,
        source_capture: QuiescentSourceHandle,
        targets: FreshTargetFactoryHandle,
    ) -> Self {
        Self {
            source_records,
            source_capture,
            targets,
        }
    }

    pub async fn select(&self) -> Result<NativeStartupSelection, StorageError> {
        if let Some(activation) = ActivationRepository::new(self.source_records.clone())
            .load()
            .await?
        {
            return match &activation.state {
                ActivationState::Active(candidate) => self
                    .open_active(
                        candidate.target.target.workspace_id,
                        &candidate.target.store,
                    )
                    .await
                    .map(NativeStartupSelection::Ready),
                ActivationState::Prepared(_)
                | ActivationState::RollbackPending(_)
                | ActivationState::RolledBack(_) => Ok(
                    NativeStartupSelection::ActivationRecoveryRequired(activation),
                ),
            };
        }

        let installations = NativeInstallationRepository::new(self.source_records.clone());
        if let Some(installation) = installations.load().await? {
            return Ok(NativeStartupSelection::Ready(NativeWorkspaceStore {
                workspace_id: installation.value.workspace_id,
                records: self.source_records.clone(),
                target: None,
            }));
        }

        let source = self.source_capture.capture_quiescent().await?;
        if SourceDocument::ALL
            .into_iter()
            .any(|document| source.get(document).is_some())
        {
            return Ok(NativeStartupSelection::MigrationRequired(MigrationSource {
                source,
            }));
        }

        let workspace_id = WorkspaceId::new();
        match installations
            .create_workspace(workspace_id, "Rustman".into())
            .await
        {
            Ok(_) => Ok(NativeStartupSelection::Ready(NativeWorkspaceStore {
                workspace_id,
                records: self.source_records.clone(),
                target: None,
            })),
            Err(StorageError::Conflict) => {
                let existing = installations.load().await?.ok_or(StorageError::Conflict)?;
                Ok(NativeStartupSelection::Ready(NativeWorkspaceStore {
                    workspace_id: existing.value.workspace_id,
                    records: self.source_records.clone(),
                    target: None,
                }))
            }
            Err(error) => Err(error),
        }
    }

    async fn open_active(
        &self,
        workspace_id: WorkspaceId,
        receipt: &RetainedStoreReceipt,
    ) -> Result<NativeWorkspaceStore, StorageError> {
        let target = self.targets.reopen(receipt).await?;
        let records = target.records();
        if let Err(error) = WorkspaceCatalog::new(records.clone())
            .workspace(workspace_id)
            .await
        {
            let _ = target.retain().await;
            return Err(match error {
                StorageError::NotFound => StorageError::InvalidDocument,
                other => other,
            });
        }
        Ok(NativeWorkspaceStore {
            workspace_id,
            records,
            target: Some(OpenedTarget {
                owner: target,
                receipt: receipt.clone(),
            }),
        })
    }
}

pub enum NativeStartupSelection {
    Ready(NativeWorkspaceStore),
    MigrationRequired(MigrationSource),
    ActivationRecoveryRequired(ActivationReceipt),
}

pub struct MigrationSource {
    source: SourceBundle,
}

impl MigrationSource {
    pub fn bundle(&self) -> &SourceBundle {
        &self.source
    }

    pub fn fingerprints(&self) -> Vec<SourceFingerprint> {
        self.source.fingerprints()
    }

    pub fn into_bundle(self) -> SourceBundle {
        self.source
    }
}

pub struct NativeWorkspaceStore {
    workspace_id: WorkspaceId,
    records: RecordStoreHandle,
    target: Option<OpenedTarget>,
}

impl NativeWorkspaceStore {
    /// Resolves a selected database without initialization, migration or target traversal.
    /// The host retains the previous workspace until all candidate state is validated.
    pub async fn open_existing(records: RecordStoreHandle) -> Result<Self, StorageError> {
        if ActivationRepository::new(records.clone())
            .load()
            .await?
            .is_some()
        {
            return Err(StorageError::InvalidInput(
                "Select the native workspace directory, not a legacy migration root".into(),
            ));
        }
        let installation = NativeInstallationRepository::new(records.clone())
            .load()
            .await?
            .ok_or(StorageError::NotFound)?;
        Ok(Self {
            workspace_id: installation.value.workspace_id,
            records,
            target: None,
        })
    }

    pub fn workspace_id(&self) -> WorkspaceId {
        self.workspace_id
    }

    pub fn records(&self) -> RecordStoreHandle {
        self.records.clone()
    }

    /// The infrastructure factory resolves this receipt to the active target directory.
    pub fn retained_target(&self) -> Option<&RetainedStoreReceipt> {
        self.target.as_ref().map(|target| &target.receipt)
    }

    pub async fn close(mut self) -> Result<(), StorageError> {
        let Some(target) = self.target.take() else {
            return Ok(());
        };
        let retained = target.owner.retain().await?;
        if retained != target.receipt {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }
}

struct OpenedTarget {
    owner: Box<dyn DisposableTarget>,
    receipt: RetainedStoreReceipt,
}
