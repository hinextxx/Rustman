use super::*;
use rustman_application::history::{
    HistoryDeletePlan, HistoryDeleteResolution, HistoryDeleteScope,
};

pub(super) struct PendingHistoryDelete {
    pub operation: uuid::Uuid,
    pub plan: HistoryDeletePlan,
    pub attempted: bool,
}

impl NativeGuiController {
    pub(super) async fn prepare_history_delete(
        &mut self,
        operation: uuid::Uuid,
        workspace: rustman_application::domain::WorkspaceId,
        scope: HistoryDeleteScope,
        include_starred: bool,
    ) -> Result<(), String> {
        let result = if workspace != self.workspace.workspace_id() {
            Err("Workspace changed; reopen History cleanup".into())
        } else if let Some(pending) = self.pending_history_delete.as_mut().filter(|p| p.attempted) {
            // Reopening resumes reconciliation, even if the user chose a different new scope.
            pending.operation = operation;
            Ok((pending.plan.summary().clone(), true))
        } else {
            self.pending_history_delete = None;
            match self
                .workspace
                .prepare_history_delete(scope, include_starred)
                .await
            {
                Ok(plan) => {
                    let summary = plan.summary().clone();
                    self.pending_history_delete = Some(PendingHistoryDelete {
                        operation,
                        plan,
                        attempted: false,
                    });
                    Ok((summary, false))
                }
                Err(error) => Err(storage(error)),
            }
        };
        self.tx
            .send(GuiUpdate::HistoryDeleteReview { operation, result })
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }

    pub(super) async fn finish_history_delete(
        &mut self,
        operation: uuid::Uuid,
        reconcile: bool,
    ) -> Result<(), String> {
        let result = match self
            .pending_history_delete
            .as_mut()
            .filter(|p| p.operation == operation)
        {
            None => Err("Deletion review is no longer available; review again".into()),
            Some(pending) if reconcile => self
                .workspace
                .reconcile_history_delete(&pending.plan)
                .await
                .map_err(storage),
            Some(pending) if pending.attempted => {
                Err("Check the saved result before any further deletion".into())
            }
            Some(pending) => {
                pending.attempted = true;
                self.workspace
                    .apply_history_delete(&pending.plan)
                    .await
                    .map(|()| HistoryDeleteResolution::Deleted)
                    .map_err(storage)
            }
        };
        if result.is_ok() {
            self.pending_history_delete = None;
        }
        self.history_dirty = true;
        self.tx
            .send(GuiUpdate::HistoryDeleteResult { operation, result })
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
}
