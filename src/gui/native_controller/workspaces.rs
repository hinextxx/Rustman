use super::*;
use crate::gui::workspaces::{WorkspaceCommand, WorkspaceManager, WorkspaceUpdate};

impl NativeGuiController {
    pub(crate) fn configure_workspaces(&mut self, manager: Option<WorkspaceManager>) {
        self.workspace_manager = manager;
    }

    pub(super) async fn workspace_command(
        &mut self,
        command: WorkspaceCommand,
    ) -> Result<(), String> {
        let result = if let WorkspaceCommand::Select { generation, .. } = &command {
            if self.session_save_failed || self.session_save_generation != Some(*generation) {
                Err("The current editor session has not been acknowledged; workspace selection was not changed".into())
            } else {
                self.execute_workspace_command(command).await
            }
        } else {
            self.execute_workspace_command(command).await
        };
        let update = result.unwrap_or_else(|message| WorkspaceUpdate::Failed {
            message,
            pending: self
                .workspace_manager
                .as_ref()
                .and_then(WorkspaceManager::preview),
        });
        self.tx
            .send(GuiUpdate::Workspace(update))
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }

    async fn execute_workspace_command(
        &mut self,
        command: WorkspaceCommand,
    ) -> Result<WorkspaceUpdate, String> {
        self.workspace_manager
            .as_mut()
            .ok_or("Workspace management is unavailable for this host")?
            .execute(command)
            .await
    }
}
