//! Flush the current owner before creating a new identity, then use normal protocol routing.
use super::history_inspection::HistoryInspection;
use super::*;
use gpui_kit::component::WindowExt as _;

impl RustmanAppView {
    pub(super) fn reuse_inspected_history(
        &mut self,
        state: &Entity<HistoryInspection>,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        let Some(record) = data
            .record
            .as_ref()
            .filter(|_| !data.reusing && data.error.is_none())
        else {
            return;
        };
        let operation = data.operation;
        let intent = GuiIntent::ReuseHistory {
            operation,
            workspace: record.value.workspace_id,
            history_id: record.value.id,
            revision: record.revision,
        };
        if self.command_admission_blocked || !self.flush_history_editor(cx) {
            return;
        }
        if self.queue_gui_intent(intent, cx) {
            state.update(cx, |data, cx| {
                data.reusing = true;
                cx.notify();
            });
        }
    }

    fn flush_history_editor(&mut self, cx: &mut Context<Self>) -> bool {
        match self.active_module {
            AppModule::Rest => self.flush_active_rest_request(cx),
            AppModule::Graphql => self.queue_active_graphql_update(cx),
            AppModule::Grpc => match self.grpc.update(cx, |view, cx| view.flush(cx)) {
                Ok(()) => true,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    false
                }
            },
            AppModule::Realtime => match self.realtime.mode {
                RealtimeMode::WebSocket => {
                    self.flush_active_rest_request(cx) && self.queue_websocket_payload(true, cx)
                }
                RealtimeMode::Serial => match self.serial.update(cx, |view, cx| view.flush(cx)) {
                    Ok(()) => true,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        false
                    }
                },
                RealtimeMode::Nats => match self.nats.update(cx, |view, cx| view.flush(cx)) {
                    Ok(()) => true,
                    Err(error) => { self.set_local_error_message(error, cx); false }
                },
                RealtimeMode::Redis => match self.redis.update(cx, |view, cx| view.flush(cx)) {
                    Ok(()) => true,
                    Err(error) => { self.set_local_error_message(error, cx); false }
                },
                RealtimeMode::Coap => match self.coap.update(cx, |view, cx| view.flush(cx)) {
                    Ok(()) => true,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        false
                    }
                },
                mode => {
                    self.native_realtime_request_id(mode).is_none()
                        || self.queue_native_realtime_update(mode, cx)
                }
            },
            _ => true,
        }
    }

    pub(super) fn apply_history_reused(
        &mut self,
        operation: uuid::Uuid,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .right_panel
            .history_browser
            .inspection
            .clone()
            .filter(|state| state.read(cx).operation == operation)
        else {
            return;
        };
        match result {
            Ok(id) => {
                self.right_panel.history_browser.inspection = None;
                command_admission::defer_window_operation(self.window_handle, cx, |window, cx| window.close_dialog(cx));
                self.select_request_id(id, cx);
                self.set_local_toast_message("Created a new unsaved draft; nothing sent. Review credentials, environment and scripts before Send.", cx);
            }
            Err(error) => state.update(cx, |data, cx| {
                data.reusing = false;
                data.error = Some(format!("{error}. Reopen History details before trying again; check recovery drafts if storage acknowledgement was lost."));
                cx.notify();
            }),
        }
        cx.notify();
    }
}
