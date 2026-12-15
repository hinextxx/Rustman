//! Restart selection is resolved before normal initialization or legacy migration.
use super::*;
use crate::gui::native_session::GuiHostStateValidator;
use rustman_application::{
    workspace_inspection::WorkspaceInspection, workspace_selection::WorkspaceSelectionRepository,
};

pub(super) async fn open_selected(
    executable: &Path,
    installation_database: &Path,
    installation_records: RecordStoreHandle,
    allowed_root: Option<&Path>,
) -> Result<Option<(NativeWorkspaceStore, Option<SelectedWorkspace>)>, JsonRepositoryError> {
    let Some(receipt) = WorkspaceSelectionRepository::new(installation_records.clone())
        .load()
        .await?
    else {
        return Ok(None);
    };
    let selection = receipt.value;
    let directory = installation_database
        .parent()
        .ok_or(JsonRepositoryError::InvalidDocument)?;
    if selection.directory == directory {
        // The installation lease is already held. Opening a second worker would conflict.
        let inspected = WorkspaceInspection::existing(
            installation_records.clone(),
            Some(&GuiHostStateValidator),
        )
        .await?;
        if inspected.workspace_id != selection.workspace_id {
            return Err(JsonRepositoryError::InvalidDocument);
        }
        let workspace = NativeWorkspaceStore::open_existing(installation_records).await?;
        return Ok(Some((workspace, None)));
    }
    let selected = SelectedWorkspace::reopen(
        executable,
        selection,
        allowed_root,
        StorageLimits::default(),
        Some(&GuiHostStateValidator),
    )
    .await?;
    match NativeWorkspaceStore::open_existing(selected.records()).await {
        Ok(workspace) => Ok(Some((workspace, Some(selected)))),
        Err(error) => {
            selected.close().await;
            Err(error)
        }
    }
}
