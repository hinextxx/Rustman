//! Read-only reference validation shared by workspace opening and archive inspection.
use crate::{
    desktop::DesktopState,
    documents::StorageError,
    domain::{request::RequestDefinition, CollectionId, RequestId, WorkspaceId},
    records::RecordStoreHandle,
    runner::profiles::RunProfileRepository,
    workspace::WorkspaceApplication,
    workspace::WorkspaceProjection,
};

pub struct HostStateContext<'a> {
    pub(crate) projection: &'a WorkspaceProjection,
    pub(crate) desktop: Option<&'a DesktopState>,
}

impl HostStateContext<'_> {
    pub fn workspace(&self) -> WorkspaceId {
        self.projection.workspace.value.id
    }

    /// Resolve the definition the restored desktop will actually open. Unselected
    /// recovery drafts must not validate an otherwise dangling GUI reference.
    pub fn request(&self, id: RequestId) -> Option<&RequestDefinition> {
        if let Some(draft) = self.desktop.and_then(|desktop| {
            desktop
                .open_requests
                .iter()
                .find(|tab| tab.request_id == id)
                .and_then(|tab| tab.recovery_draft)
        }) {
            return self
                .projection
                .recovery_drafts
                .iter()
                .find(|record| record.draft_id == draft && record.request_id == id)
                .map(|record| &record.definition);
        }
        self.projection
            .requests
            .iter()
            .find(|record| record.saved.request_id == id)
            .map(|record| &record.saved.definition)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostStateKind {
    GuiSession,
    DesktopLegacyState,
}

/// Hosts validate their own schema without writing records or starting runtime work.
/// This boundary does not make the application depend on GUI types.
pub trait HostStateValidator: Send + Sync {
    fn validate(
        &self,
        context: &HostStateContext<'_>,
        kind: HostStateKind,
        value: &str,
    ) -> Result<(), StorageError>;
}

pub(crate) async fn validate_catalog(
    records: RecordStoreHandle,
    projection: &WorkspaceProjection,
) -> Result<usize, StorageError> {
    let workspace = projection.workspace.value.id;
    let app = WorkspaceApplication::new(workspace, records.clone());
    if projection
        .workspace
        .value
        .selected_environment
        .is_some_and(|selected| {
            !projection
                .environments
                .iter()
                .any(|e| e.value.id == selected)
        })
    {
        return Err(StorageError::InvalidDocument);
    }
    if let Some(network) = &projection.workspace.value.network {
        crate::network_settings::validate_workspace_network_settings(network)
            .map_err(|_| StorageError::InvalidDocument)?;
    }
    for request in &projection.requests {
        if app
            .catalog()
            .request_collection(workspace, request.saved.request_id)
            .await?
            != request.collection_id
        {
            return Err(StorageError::InvalidDocument);
        }
    }

    crate::notes::CollectionNotesRepository::new(workspace, records.clone()).validate_all().await?;
    crate::simulators::event_presets::EventPresetRepository::new(workspace, records.clone()).validate_all().await?;
    crate::simulators::profiles::ServiceProfileRepository::new(workspace, records.clone()).validate_all().await?;
    crate::payload_examples::PayloadExampleRepository::new(workspace, records.clone()).validate_all().await?;
    crate::http_defaults::HttpDefaultsRepository::new(workspace, records.clone()).load().await?.configuration.validate_owners(projection)?;

    let profiles = RunProfileRepository::new(workspace, records).list().await?;
    for profile in &profiles.profiles {
        if !projection
            .collections
            .iter()
            .any(|c| c.value.id == profile.collection)
            || profile
                .environment
                .is_some_and(|id| !projection.environments.iter().any(|e| e.value.id == id))
        {
            return Err(StorageError::InvalidDocument);
        }
        for id in &profile.request_ids {
            let request = projection
                .requests
                .iter()
                .find(|r| r.saved.request_id == *id)
                .ok_or(StorageError::InvalidDocument)?;
            if !is_descendant(request.collection_id, profile.collection, projection) {
                return Err(StorageError::InvalidDocument);
            }
            for rule in profile.rules.iter().filter(|r| r.request_id == *id) {
                crate::runner::validate_request_rules(&request.saved.definition, &rule.rules)
                    .map_err(|_| StorageError::InvalidDocument)?;
            }
        }
    }

    Ok(profiles.profiles.len())
}

pub(crate) fn validate_desktop(context: &HostStateContext<'_>) -> Result<(), StorageError> {
    if let Some(desktop) = context.desktop {
        if desktop.workspace_id != context.workspace() {
            return Err(StorageError::InvalidDocument);
        }
        desktop
            .validate()
            .map_err(|_| StorageError::InvalidDocument)?;
        if desktop
            .open_requests
            .iter()
            .any(|tab| context.request(tab.request_id).is_none())
        {
            return Err(StorageError::InvalidDocument);
        }
    }
    Ok(())
}

pub(crate) fn validate_host(
    host: Option<&dyn HostStateValidator>,
    context: &HostStateContext<'_>,
    kind: HostStateKind,
    value: &str,
) -> Result<(), StorageError> {
    if value.len() > 1024 * 1024 {
        return Err(StorageError::InvalidDocument);
    }
    host.ok_or(StorageError::InvalidDocument)?
        .validate(context, kind, value)
}

fn is_descendant(
    mut current: Option<CollectionId>,
    parent: CollectionId,
    projection: &WorkspaceProjection,
) -> bool {
    // The repository projection already rejects cycles and excessive depth.
    while let Some(id) = current {
        if id == parent {
            return true;
        }
        current = projection
            .collections
            .iter()
            .find(|c| c.value.id == id)
            .and_then(|c| c.value.parent_id);
    }
    false
}
