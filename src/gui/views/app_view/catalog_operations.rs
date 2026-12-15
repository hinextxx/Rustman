//! One reviewed deletion flow for the catalog and protocol-specific menus.
use super::*;
use gpui_kit::component::{Disableable, WindowExt as _, label::Label};
use rustman_application::{
    desktop_workspace::CatalogDeleteSummary,
    domain::{WorkspaceId, catalog::Member, request::ProtocolDefinition},
};

pub(super) struct DeleteReview {
    operation: uuid::Uuid,
    workspace: (WorkspaceId, std::path::PathBuf),
    item: Member,
    summary: Option<CatalogDeleteSummary>,
    busy: bool,
    submitting: bool,
    error: Option<String>,
}

impl RustmanAppView {
    fn deletion_clients_idle(&self, cx: &App) -> bool {
        !self
            .view
            .requests
            .iter()
            .any(|r| r.is_pending || r.ws_is_connected)
            && self.runner.as_ref().is_none_or(|r| r.running.is_none())
            && self.graphql.connection_state == ConnectionState::Disconnected
            && !self.graphql.is_operation_pending
            && !self.graphql.native_request_creation_pending
            && !self.graphql.native_request_save_pending
            && self.realtime.native_request_save_pending.is_empty()
            && self.grpc.read(cx).endpoint_editable()
            && (0..8).all(|index| !self.realtime_editor_busy(RealtimeMode::from_index(index), cx))
    }

    pub(super) fn open_catalog_delete(&mut self, item: Member, cx: &mut Context<Self>) {
        if !self.deletion_clients_idle(cx) {
            self.set_local_error_message(
                "Stop active client requests, connections and Runner executions before deleting",
                cx,
            );
            return;
        }
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        if self.snapshot.sidebar.requests.iter().any(|request| {
            request.id == self.rest.active_request_id
                && matches!(
                    request.definition.protocol,
                    ProtocolDefinition::Http(_) | ProtocolDefinition::Websocket(_)
                )
        }) && !self.flush_active_rest_request(cx)
        {
            return;
        }
        if self
            .graphql
            .drafts
            .get(self.graphql.active_draft_index)
            .is_some_and(|d| d.request_id.is_some())
            && !self.queue_active_graphql_update(cx)
        {
            return;
        }
        for mode in [
            RealtimeMode::Sse,
            RealtimeMode::SocketIo,
            RealtimeMode::Mqtt,
            RealtimeMode::Tcp,
            RealtimeMode::Udp,
        ] {
            if self.native_realtime_request_id(mode).is_some()
                && !self.queue_native_realtime_update(mode, cx)
            {
                return;
            }
        }
        for result in [
            self.grpc.update(cx, |view, cx| {
                if view.request_id().is_some() {
                    view.flush(cx)
                } else {
                    Ok(())
                }
            }),
            self.coap.update(cx, |view, cx| {
                if view.request_id().is_some() {
                    view.flush(cx)
                } else {
                    Ok(())
                }
            }),
            self.serial.update(cx, |view, cx| {
                if view.request_id().is_some() {
                    view.flush(cx)
                } else {
                    Ok(())
                }
            }),
        ] {
            if let Err(error) = result {
                self.set_local_error_message(error, cx);
                return;
            }
        }
        let state = cx.new(|_| DeleteReview {
            operation: uuid::Uuid::new_v4(),
            workspace,
            item,
            summary: None,
            busy: false,
            submitting: false,
            error: None,
        });
        self.catalog_delete = Some(state.clone());
        self.review_catalog_delete(&state, cx);
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let data = state.read(cx);
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(600.));
            let mut body = layout.content().gap_2();
            if let Some(summary) = &data.summary {
                body = body.child(Label::new(summary.name.clone()).whitespace_normal())
                    .child(Label::new(format!("Collections: {} | Requests: {} | Unsaved: {} | Recovery drafts: {}", summary.collections.len(), summary.requests.len(), summary.unsaved_requests, summary.recovery_drafts)).whitespace_normal())
                    .child(Label::new("Permanently remove these items, their examples and scoped defaults. Unsaved changes are discarded only after storage confirms deletion. Other items and execution history are retained.").text_sm().whitespace_normal());
            }
            if data.busy { body = body.child(if data.submitting { "Deleting..." } else { "Reviewing saved items..." }); }
            if let Some(error) = &data.error { body = body.child(Label::new(error.clone()).whitespace_normal().text_color(cx.theme().danger)); }
            let cancel = owner.clone(); let cancel_state = state.clone();
            let submit = owner.clone(); let submit_state = state.clone();
            let discard = owner.clone(); let discard_state = state.clone();
            let busy = data.busy;
            let ready = data.summary.is_some() && data.error.is_none();
            layout.frame(dialog).title(tr("Review deletion")).close_button(!busy).keyboard(!busy)
                .child(layout.scrolling_form(if ready { px(180.) } else { px(112.) }).child(body))
                .child(h_flex().gap_2().justify_end()
                    .child(Button::new("catalog-delete-cancel").label(tr("Cancel")).disabled(busy).on_click(move |_, window, cx| {
                        cancel.update(cx, |this, cx| this.cancel_catalog_delete(&cancel_state, cx));
                        window.close_dialog(cx);
                    }))
                    .child(Button::new("catalog-delete-confirm").label(if ready { "Delete permanently" } else { "Review again" }).with_variant(if ready { ButtonVariant::Danger } else { ButtonVariant::Primary }).disabled(busy)
                        .on_click(move |_, _, cx| submit.update(cx, |this, cx| {
                            if ready { this.confirm_catalog_delete(&submit_state, cx); } else { this.review_catalog_delete(&submit_state, cx); }
                        }))))
                .on_close(move |_, _, cx| discard.update(cx, |this, cx| this.cancel_catalog_delete(&discard_state, cx)))
        });
    }

    fn review_catalog_delete(&mut self, state: &Entity<DeleteReview>, cx: &mut Context<Self>) {
        let data = state.read(cx);
        if data.busy
            || self.workspaces.identity().as_ref() != Some(&data.workspace)
            || !self.deletion_clients_idle(cx)
        {
            return;
        }
        let operation = uuid::Uuid::new_v4();
        if self.send_catalog_review_command(
            state,
            GuiIntent::PreviewCatalogDelete {
                operation,
                workspace: data.workspace.0,
                item: data.item.clone(),
            },
            cx,
        ) {
            state.update(cx, |s, cx| {
                s.operation = operation;
                s.busy = true;
                s.summary = None;
                s.error = None;
                cx.notify();
            });
        }
    }

    fn confirm_catalog_delete(&mut self, state: &Entity<DeleteReview>, cx: &mut Context<Self>) {
        let data = state.read(cx);
        if data.busy || data.summary.is_none() || data.error.is_some() {
            return;
        }
        if self.workspaces.identity().as_ref() != Some(&data.workspace)
            || !self.deletion_clients_idle(cx)
        {
            state.update(cx, |s, cx| {
                s.error = Some(
                    "Workspace or client activity changed; close this dialog and review again"
                        .into(),
                );
                cx.notify();
            });
            return;
        }
        if self.send_catalog_review_command(
            state,
            GuiIntent::ApplyCatalogDelete {
                operation: data.operation,
            },
            cx,
        ) {
            state.update(cx, |s, cx| {
                s.busy = true;
                s.submitting = true;
                cx.notify();
            });
        }
    }

    fn send_catalog_review_command(
        &mut self,
        state: &Entity<DeleteReview>,
        intent: GuiIntent,
        cx: &mut Context<Self>,
    ) -> bool {
        let error =
            if self.command_admission_blocked || self.workspaces.frozen || self.workspaces.recovery
            {
                Some("Resolve the pending workspace change before reviewing deletion".to_owned())
            } else {
                self.tx
                    .send(intent)
                    .err()
                    .map(|error| error.message().to_owned())
            };
        if let Some(error) = error {
            state.update(cx, |s, cx| {
                s.error = Some(error);
                cx.notify();
            });
            false
        } else {
            true
        }
    }

    fn cancel_catalog_delete(&mut self, state: &Entity<DeleteReview>, cx: &mut Context<Self>) {
        let data = state.read(cx);
        if data.submitting {
            return;
        }
        self.queue_gui_intent(
            GuiIntent::CancelCatalogDelete {
                operation: data.operation,
            },
            cx,
        );
        if self.catalog_delete.as_ref() == Some(state) {
            self.catalog_delete = None;
        }
    }

    pub(super) fn apply_catalog_delete_preview(
        &mut self,
        operation: uuid::Uuid,
        result: Result<CatalogDeleteSummary, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .catalog_delete
            .clone()
            .filter(|s| s.read(cx).operation == operation)
        else {
            return;
        };
        state.update(cx, |s, cx| {
            s.busy = false;
            match result {
                Ok(summary) => s.summary = Some(summary),
                Err(error) => s.error = Some(error),
            }
            cx.notify();
        });
    }

    pub(super) fn apply_catalog_deleted(
        &mut self,
        operation: uuid::Uuid,
        result: Result<CatalogDeleteSummary, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .catalog_delete
            .clone()
            .filter(|s| s.read(cx).operation == operation)
        else {
            return;
        };
        match result {
            Ok(summary) => {
                for id in summary.requests { self.remap_request_variables_after_request_delete(&id.to_string(), cx); }
                for id in summary.collections { self.right_panel.collapsed_collection_ids.remove(&id.to_string()); }
                self.catalog_delete = None;
                self.set_local_toast_message("Deleted reviewed items", cx);
                command_admission::defer_window_operation(self.window_handle, cx, |window, cx| window.close_dialog(cx));
            }
            Err(error) => state.update(cx, |s, cx| {
                s.busy = false; s.submitting = false; s.summary = None;
                s.error = Some(format!("{error}. Local tabs and edits were retained. If the acknowledgment is uncertain, reload the workspace before any retry."));
                cx.notify();
            }),
        }
    }
}
