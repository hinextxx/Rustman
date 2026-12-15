use super::*;
use crate::gui::legacy::LegacyHistoryEntry;
use rustman_application::domain::{
    history::{HistoryEntry, HistoryOrigin},
    ExecutionId,
};

pub(crate) fn archive(
    source: &LegacyHistoryEntry,
    manifest: &InventoryManifest,
    index: usize,
) -> Result<HistoryEntry, PreviewError> {
    let request = history_request(source)?;
    let source_id: ExecutionId =
        serde_json::from_value(serde_json::Value::String(source.id.clone()))
            .map_err(|_| PreviewError::InvalidSource)?;
    let entry = HistoryEntry {
        id: *manifest
            .supplements
            .history
            .get(index)
            .ok_or(PreviewError::InvalidSource)?,
        workspace_id: manifest.project.workspace_id,
        created_at_ms: source.created_at_ms,
        starred: source.starred,
        request,
        status_text: source.response.status_code.clone(),
        duration_text: source.response.duration.clone(),
        origin: HistoryOrigin::Imported {
            migration_id: manifest.id,
            source_id,
            source_index: index,
        },
    };
    entry.validate().map_err(|_| PreviewError::InvalidSource)?;
    Ok(entry)
}

pub(crate) fn history_request(
    source: &LegacyHistoryEntry,
) -> Result<RequestDefinition, PreviewError> {
    let definition = source
        .request
        .clone_into_native()
        .map_err(|_| PreviewError::InvalidSource)?;
    definition
        .validate_for_save()
        .map_err(|_| PreviewError::InvalidSource)?;
    Ok(definition)
}
