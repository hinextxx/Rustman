use super::{
    snapshot::CapturedRecords, CaptureOptions, CaptureSummary, HostStateContext, HostStateKind,
    HostStateValidator,
};
use crate::{
    desktop::DesktopRepository,
    documents::{DocumentKey, StorageError},
    domain::WorkspaceId,
    records::RecordStore,
    runner::reports::RunReportRepository,
    workspace::WorkspaceApplication,
    workspace_validation::{validate_catalog, validate_desktop, validate_host},
};
use std::sync::Arc;

pub(super) async fn validate(
    records: Arc<CapturedRecords>,
    workspace: WorkspaceId,
    options: CaptureOptions,
    host: Option<&dyn HostStateValidator>,
) -> Result<CaptureSummary, StorageError> {
    let projection = WorkspaceApplication::new(workspace, records.clone())
        .projection()
        .await?;
    // A native read may mask credential-bearing Redis endpoints from older
    // releases. A raw snapshot must never carry the original text into an archive.
    for request in projection.requests.iter().map(|r| &r.saved.definition)
        .chain(projection.recovery_drafts.iter().map(|d| &d.definition))
        .chain(projection.history.iter().map(|h| &h.value.request))
    {
        if let crate::domain::request::ProtocolDefinition::Redis(redis) = &request.protocol {
            redis.validate_for_save().map_err(|_| StorageError::InvalidDocument)?;
        }
    }
    let profiles = validate_catalog(records.clone(), &projection).await?;

    let desktop = if options.recovery {
        DesktopRepository::new(workspace, records.clone())
            .load()
            .await?
    } else {
        None
    };
    let context = HostStateContext {
        projection: &projection,
        desktop: desktop.as_ref().map(|record| &record.value),
    };
    validate_desktop(&context)?;
    let mut host_records = 0;
    if let Some(desktop) = &desktop {
        if let Some(opaque) = &desktop.value.opaque_host_state {
            if !options.host_state {
                return Err(StorageError::InvalidDocument);
            }
            validate_host(host, &context, HostStateKind::DesktopLegacyState, opaque)?;
            host_records += 1;
        }
    }
    if options.host_state {
        let key = DocumentKey::new("native-gui-session", workspace.to_string())?;
        let captured = records.read(&[key]).await?;
        if let Some(value) = captured
            .first()
            .and_then(Option::as_ref)
            .and_then(|r| r.value.as_deref())
        {
            validate_host(host, &context, HostStateKind::GuiSession, value)?;
            host_records += 1;
        }
    }
    let reports = if options.history {
        RunReportRepository::new(workspace, records.clone())
            .list()
            .await?
            .len()
    } else {
        0
    };
    Ok(CaptureSummary {
        workspace,
        records: records.len(),
        bytes: records.bytes(),
        collections: projection.collections.len(),
        requests: projection.requests.len(),
        environments: projection.environments.len(),
        profiles,
        recovery_drafts: projection.recovery_drafts.len(),
        history: projection.history.len(),
        reports,
        host_records,
    })
}
