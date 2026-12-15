//! Read-only workspace capture and validation, separate from file publication and activation.
mod archive;
mod inventory;
mod snapshot;
mod validation;
mod restore;
pub use crate::workspace_validation::{HostStateContext, HostStateKind, HostStateValidator};
pub use archive::{ArchiveInspection, ArchivePolicy, ARCHIVE_WARNING, MAX_ARCHIVE_BYTES};
pub use restore::{restore_workspace, RestorePayload, RestoreTarget, RestoreTargetFactory, RestoredWorkspace};

use crate::{
    documents::StorageError,
    domain::WorkspaceId,
    records::{RecordSnapshot, RecordStoreHandle},
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Optional private data is never silently included in the default capture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureOptions {
    pub recovery: bool,
    pub history: bool,
    pub host_state: bool,
}

/// Counts and identities only: no names, paths, credentials or saved input values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureSummary {
    pub workspace: WorkspaceId,
    pub records: usize,
    pub bytes: usize,
    pub collections: usize,
    pub requests: usize,
    pub environments: usize,
    pub profiles: usize,
    pub recovery_drafts: usize,
    pub history: usize,
    pub reports: usize,
    pub host_records: usize,
}

/// Consistent private plaintext, not a redacted archive or a restore authorization.
pub struct WorkspaceCapture {
    records: Arc<snapshot::CapturedRecords>,
    options: CaptureOptions,
    summary: CaptureSummary,
}

impl std::fmt::Debug for WorkspaceCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceCapture")
            .field("summary", &self.summary)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl WorkspaceCapture {
    pub async fn capture(
        records: RecordStoreHandle,
        workspace: WorkspaceId,
        options: CaptureOptions,
        host: Option<&dyn HostStateValidator>,
    ) -> Result<Self, StorageError> {
        let scope = inventory::scope(workspace, options)?;
        let captured = records.snapshot(&scope).await?;
        Self::from_snapshot(captured, workspace, options, host).await
    }

    pub(crate) async fn from_snapshot(
        captured: RecordSnapshot,
        workspace: WorkspaceId,
        options: CaptureOptions,
        host: Option<&dyn HostStateValidator>,
    ) -> Result<Self, StorageError> {
        let records = Arc::new(snapshot::CapturedRecords::new(
            captured, workspace, options,
        )?);
        // All repository reads below use this immutable capture, never the live owner.
        let summary = validation::validate(records.clone(), workspace, options, host)
            .await
            .map_err(|_| StorageError::InvalidDocument)?;
        if !records.all_visited()? {
            return Err(StorageError::InvalidDocument);
        }
        Ok(Self {
            records,
            options,
            summary,
        })
    }

    pub fn summary(&self) -> &CaptureSummary {
        &self.summary
    }

    pub fn options(&self) -> CaptureOptions {
        self.options
    }

    /// Retained plaintext byte count, not encoded archive size.
    pub fn retained_bytes(&self) -> usize {
        self.records.bytes()
    }
}
