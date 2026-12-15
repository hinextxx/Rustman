//! Isolated restoration policy. Current installation records are never a target.
use super::{
    inventory, ArchiveInspection, ArchivePolicy, CaptureOptions, CaptureSummary,
    HostStateValidator, WorkspaceCapture,
};
use crate::{
    documents::StorageError,
    domain::{StorageReservationId, WorkspaceId},
    installation::NativeInstallationRepository,
    records::{RecordSnapshot, RecordSnapshotScope, RecordStoreHandle},
};
use async_trait::async_trait;

/// Constructed only from a validated archive; contains private plaintext.
pub struct RestorePayload {
    scope: RecordSnapshotScope,
    snapshot: RecordSnapshot,
}
impl RestorePayload {
    pub fn scope(&self) -> &RecordSnapshotScope {
        &self.scope
    }
    pub fn snapshot(&self) -> &RecordSnapshot {
        &self.snapshot
    }
}

/// An owned, newly created destination, inaccessible to the active workspace.
/// Dropping/canceling may leave an inactive pending directory, never activate it.
#[async_trait]
pub trait RestoreTarget: Send {
    fn records(&self) -> Result<RecordStoreHandle, StorageError>;
    async fn install(&self, payload: &RestorePayload) -> Result<(), StorageError>;
    async fn reopen(&mut self) -> Result<(), StorageError>;
    /// Closes the owner and publishes the validated destination as ready to open.
    async fn finish(self: Box<Self>) -> Result<(), StorageError>;
    /// Removes only this operation's isolated pending target, after closing its owner.
    async fn discard(self: Box<Self>) -> Result<(), StorageError>;
}

#[async_trait]
pub trait RestoreTargetFactory: Send + Sync {
    async fn create_new(
        &self,
        id: StorageReservationId,
    ) -> Result<Box<dyn RestoreTarget>, StorageError>;
}

/// A ready but inactive workspace. A host must separately offer opening/activation.
#[derive(Clone, Debug)]
pub struct RestoredWorkspace {
    reservation: StorageReservationId,
    workspace: WorkspaceId,
    options: CaptureOptions,
    policy: ArchivePolicy,
    summary: CaptureSummary,
}
impl RestoredWorkspace {
    pub fn reservation(&self) -> StorageReservationId {
        self.reservation
    }
    pub fn workspace(&self) -> WorkspaceId {
        self.workspace
    }
    pub fn options(&self) -> CaptureOptions {
        self.options
    }
    pub fn policy(&self) -> ArchivePolicy {
        self.policy
    }
    pub fn summary(&self) -> &CaptureSummary {
        &self.summary
    }
}

pub async fn restore_workspace(
    archive: ArchiveInspection,
    factory: &dyn RestoreTargetFactory,
    host: Option<&dyn HostStateValidator>,
) -> Result<RestoredWorkspace, StorageError> {
    let capture = archive.capture();
    let workspace = capture.summary().workspace;
    let payload = RestorePayload {
        scope: inventory::scope(workspace, capture.options())?,
        snapshot: RecordSnapshot {
            records: capture.records.rows().to_vec(),
        },
    };
    let id = StorageReservationId::new();
    let mut target = factory.create_new(id).await?;
    let result = prepare(target.as_mut(), &payload, capture, host).await;
    if let Err(error) = result {
        return match target.discard().await {
            Ok(()) => Err(error),
            Err(_) => Err(StorageError::Backend(
                "Restore failed; its inactive pending target could not be removed".into(),
            )),
        };
    }
    target.finish().await?;
    Ok(RestoredWorkspace {
        reservation: id,
        workspace,
        options: capture.options(),
        policy: archive.policy(),
        summary: capture.summary().clone(),
    })
}

async fn prepare(
    target: &mut dyn RestoreTarget,
    payload: &RestorePayload,
    expected: &WorkspaceCapture,
    host: Option<&dyn HostStateValidator>,
) -> Result<(), StorageError> {
    target.install(payload).await?;
    target.reopen().await?;
    verify(target.records()?, expected, host).await?;
    // Generate a new installation root in the isolated database. Never restore an old root.
    NativeInstallationRepository::new(target.records()?)
        .create(expected.summary().workspace)
        .await?;
    target.reopen().await?;
    let root = NativeInstallationRepository::new(target.records()?)
        .load()
        .await?
        .ok_or(StorageError::InvalidDocument)?;
    if root.value.workspace_id != expected.summary().workspace {
        return Err(StorageError::InvalidDocument);
    }
    verify(target.records()?, expected, host).await
}

async fn verify(
    records: RecordStoreHandle,
    expected: &WorkspaceCapture,
    host: Option<&dyn HostStateValidator>,
) -> Result<(), StorageError> {
    let actual = WorkspaceCapture::capture(
        records,
        expected.summary().workspace,
        expected.options(),
        host,
    )
    .await?;
    if actual.records.rows().len() != expected.records.rows().len()
        || !actual
            .records
            .rows()
            .iter()
            .zip(expected.records.rows())
            .all(|((key, record), (expected_key, expected_record))| {
                key == expected_key
                    && record.revision == expected_record.revision
                    && record.value == expected_record.value
            })
    {
        return Err(StorageError::InvalidDocument);
    }
    Ok(())
}
