use super::*;
use rustman_application::diagnostics::{ControllerResources, DiagnosticSnapshot};
impl NativeGuiController {
    pub(super) async fn preview_diagnostics(&self) -> Result<(), String> {
        let projection = self.workspace.projection().await.map_err(storage)?;
        let resources = ControllerResources {
            tracked_tasks: self.tasks.len(),
            active_executions: self.executions.active_count(),
            pending_http: self.pending_http.len(),
            open_websockets: self.websockets.len(),
            runner_active: self.runner.is_some(),
            oauth_active: self.oauth_job.is_some(),
            closing: self.closing,
            cleanup_failed: self
                .cleanup_failed
                .load(std::sync::atomic::Ordering::Acquire),
            session_save_failed: self.session_save_failed,
        };
        let snapshot =
            DiagnosticSnapshot::capture(&projection, resources, self.last_scenario_report.as_ref());
        self.tx
            .send(GuiUpdate::DiagnosticPreview { snapshot })
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
}
