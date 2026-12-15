//! Candidate preflight only: no desktop normalization, migration, writes or runtime work.
mod reads;

use crate::{
    desktop::DesktopRepository,
    documents::{DocumentKey, StorageError},
    records::RecordStoreHandle,
    runner::reports::RunReportRepository,
    startup::NativeWorkspaceStore,
    workspace::WorkspaceApplication,
    workspace_validation::{
        validate_catalog, validate_desktop, validate_host, HostStateContext, HostStateKind,
        HostStateValidator,
    },
};
use rustman_domain::WorkspaceId;
use std::sync::Arc;

/// An inert preview, not an activation receipt. Never retain request values in diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceInspection {
    pub workspace_id: WorkspaceId,
    pub collections: usize,
    pub requests: usize,
    pub environments: usize,
    pub recovery_drafts: usize,
    pub open_tabs: usize,
    pub profiles: usize,
    pub history: usize,
    pub reports: usize,
    pub host_records: usize,
}

impl WorkspaceInspection {
    /// The caller must hold the candidate's exclusive owner and admit no writes until
    /// inspection finishes. This is a bounded paged read, not a live-store snapshot.
    /// A later activation must revalidate if the owner has been released or mutated.
    pub async fn existing(
        records: RecordStoreHandle,
        host: Option<&dyn HostStateValidator>,
    ) -> Result<Self, StorageError> {
        let guarded = Arc::new(reads::InspectionReads::new(records));
        let records: RecordStoreHandle = guarded.clone();
        let root = NativeWorkspaceStore::open_existing(records.clone()).await?;
        let workspace_id = root.workspace_id();
        let projection = WorkspaceApplication::new(workspace_id, records.clone())
            .projection()
            .await?;
        let profiles = validate_catalog(records.clone(), &projection).await?;
        let desktop = DesktopRepository::new(workspace_id, records.clone())
            .load()
            .await?;
        let context = HostStateContext {
            projection: &projection,
            desktop: desktop.as_ref().map(|record| &record.value),
        };
        validate_desktop(&context)?;
        let mut host_records = 0;
        if let Some(value) = desktop
            .as_ref()
            .and_then(|record| record.value.opaque_host_state.as_deref())
        {
            validate_host(host, &context, HostStateKind::DesktopLegacyState, value)?;
            host_records += 1;
        }
        let key = DocumentKey::new("native-gui-session", workspace_id.to_string())?;
        let mut session = records.read(&[key]).await?;
        if let Some(record) = session.pop().flatten() {
            // The GUI loader cannot load a tombstoned session. Do not turn it into defaults.
            let value = record.value.ok_or(StorageError::InvalidDocument)?;
            validate_host(host, &context, HostStateKind::GuiSession, &value)?;
            host_records += 1;
        }
        let reports = RunReportRepository::new(workspace_id, records)
            .list()
            .await?
            .len();
        for namespace in ["native-collection", "native-request-location"] {
            guarded
                .audit_namespace(format!("{namespace}/{workspace_id}"))
                .await?;
        }
        Ok(Self {
            workspace_id,
            collections: projection.collections.len(),
            requests: projection.requests.len(),
            environments: projection.environments.len(),
            recovery_drafts: projection.recovery_drafts.len(),
            open_tabs: desktop
                .as_ref()
                .map_or(0, |state| state.value.open_requests.len()),
            profiles,
            history: projection.history.len(),
            reports,
            host_records,
        })
    }
}
