use super::*;
use rustman_application::{desktop_workspace::CatalogDeleteSummary, domain::catalog::Member};

impl NativeGuiController {
    pub(super) fn admit_catalog_delete(
        &self,
        summary: &CatalogDeleteSummary,
    ) -> Result<(), String> {
        if self.runner.is_some()
            || summary.requests.iter().any(|id| {
                self.pending_http.contains_key(id)
                    || self.websockets.contains_key(id)
                    || self
                        .runtimes
                        .get(id)
                        .is_some_and(|r| r.is_pending || r.ws_is_connected)
            })
        {
            return Err(
                "Stop active requests and Runner executions before deleting these items".into(),
            );
        }
        Ok(())
    }

    pub(super) async fn preview_catalog_delete(
        &mut self,
        operation: uuid::Uuid,
        workspace: rustman_application::domain::WorkspaceId,
        item: Member,
    ) -> Result<(), String> {
        self.pending_delete = None;
        let result = async {
            if workspace != self.workspace.workspace_id() {
                return Err("Workspace changed; reopen Delete".into());
            }
            let plan = self
                .workspace
                .prepare_catalog_delete(item)
                .await
                .map_err(storage)?;
            self.admit_catalog_delete(plan.summary())?;
            let summary = plan.summary().clone();
            self.pending_delete = Some((operation, plan));
            Ok(summary)
        }
        .await;
        self.tx
            .send(GuiUpdate::CatalogDeletePreview { operation, result })
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }

    pub(super) async fn apply_catalog_delete(
        &mut self,
        operation: uuid::Uuid,
    ) -> Result<(), String> {
        let result = async {
            let Some((expected, plan)) = self.pending_delete.take() else {
                return Err("Deletion review expired; review again".into());
            };
            if expected != operation {
                return Err("Deletion review changed; review again".into());
            }
            self.admit_catalog_delete(plan.summary())?;
            let summary = self
                .workspace
                .apply_catalog_delete(plan)
                .await
                .map_err(storage)?;
            for id in &summary.requests {
                self.retire_request_runtime(*id);
            }
            if self.selection.request_id.as_ref().is_some_and(|selected| {
                summary
                    .requests
                    .iter()
                    .any(|id| id.to_string() == *selected)
            }) {
                self.selection.request_id = None;
            }
            if self
                .selection
                .collection_id
                .as_ref()
                .is_some_and(|selected| {
                    summary
                        .collections
                        .iter()
                        .any(|id| id.to_string() == *selected)
                })
            {
                self.selection.collection_id = None;
            }
            Ok(summary)
        }
        .await;
        self.tx
            .send(GuiUpdate::CatalogDeleted { operation, result })
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
}
