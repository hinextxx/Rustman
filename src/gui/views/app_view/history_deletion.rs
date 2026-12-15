//! Reviewed History cleanup never mutates request editors or silently deletes starred rows.
use super::*;
use gpui_kit::component::{Disableable, WindowExt as _, checkbox::Checkbox, label::Label};
use rustman_application::{
    domain::WorkspaceId,
    history::{HistoryDeleteResolution, HistoryDeleteScope, HistoryDeleteSummary},
};

pub(super) struct HistoryDeleteReview {
    operation: uuid::Uuid,
    workspace: WorkspaceId,
    scope: HistoryDeleteScope,
    include_starred: bool,
    summary: Option<HistoryDeleteSummary>,
    reconcile: bool,
    busy: bool,
    error: Option<String>,
}

impl RustmanAppView {
    pub(super) fn open_history_delete(
        &mut self,
        scope: HistoryDeleteScope,
        cx: &mut Context<Self>,
    ) {
        let Some((workspace, _)) = self.workspaces.identity() else {
            return;
        };
        let state = cx.new(|_| HistoryDeleteReview {
            operation: uuid::Uuid::new_v4(),
            workspace,
            scope,
            include_starred: false,
            summary: None,
            reconcile: false,
            busy: false,
            error: None,
        });
        self.right_panel.history_browser.deletion = Some(state.clone());
        self.review_history_delete(&state, cx);
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let data = state.read(cx);
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
            let mut content = layout.content().gap_2();
            if let Some(summary) = &data.summary {
                content = content.child(Label::new(summary.scope.clone()).whitespace_normal())
                    .child(Label::new(format!("Delete {} entries ({} starred). Keep {} matching starred entries.", summary.entries, summary.starred, summary.retained_starred)).whitespace_normal());
            }
            if data.busy { content = content.child(tr("Checking History storage...")); }
            if let Some(error) = &data.error { content = content.child(Label::new(error.clone()).text_color(cx.theme().danger).whitespace_normal()); }
            content = content.child(Label::new(if data.reconcile {
                "A previous write has not been acknowledged. Check its saved result; do not repeat deletion. This may be an earlier scope, not the newly chosen filter."
            } else { "Review freezes entry identities and revisions. New entries after this review are not included. Requests, current drafts and environments are untouched. Limit: 1024 deletions per transaction." }).text_sm().whitespace_normal());
            let toggle = owner.clone(); let toggle_state = state.clone();
            let all = owner.clone(); let all_state = state.clone();
            let filtered = owner.clone(); let filtered_state = state.clone();
            let cancel = owner.clone(); let cancel_state = state.clone();
            let submit = owner.clone(); let submit_state = state.clone();
            let discard = owner.clone(); let discard_state = state.clone();
            let ready = data.summary.as_ref().is_some_and(|s| s.entries > 0) && data.error.is_none();
            let reconcile = data.reconcile;
            layout.frame(dialog).title(tr("Review History deletion")).close_button(!data.busy).keyboard(!data.busy)
                .child(h_flex().gap_2()
                    .child(Button::new("history-delete-filtered").small().ghost().label(tr("Current filter")).disabled(data.busy || reconcile)
                        .on_click(move |_, _, cx| filtered.update(cx, |this, cx| {
                            let filter = this.right_panel.history_browser.filter.clone();
                            filtered_state.update(cx, |state, _| state.scope = HistoryDeleteScope::Filtered(filter));
                            this.review_history_delete(&filtered_state, cx);
                        })))
                    .child(Button::new("history-delete-all").small().ghost().label(tr("All history")).disabled(data.busy || reconcile)
                        .on_click(move |_, _, cx| all.update(cx, |this, cx| {
                            all_state.update(cx, |state, _| state.scope = HistoryDeleteScope::All);
                            this.review_history_delete(&all_state, cx);
                        }))))
                .child(Checkbox::new("history-delete-starred").label(tr("Include starred entries")).checked(data.include_starred).disabled(data.busy || reconcile)
                    .on_click(move |checked, _, cx| toggle.update(cx, |this, cx| {
                        toggle_state.update(cx, |state, _| state.include_starred = *checked);
                        this.review_history_delete(&toggle_state, cx);
                    })))
                .child(layout.scrolling_form(px(190.)).child(content))
                .child(h_flex().justify_end().gap_2()
                    .child(Button::new("history-delete-cancel").label(if reconcile { tr("Review later") } else { tr("Cancel") }).disabled(data.busy)
                        .on_click(move |_, window, cx| {
                            cancel.update(cx, |this, cx| this.cancel_history_delete(&cancel_state, cx));
                            window.close_dialog(cx);
                        }))
                    .child(Button::new("history-delete-confirm").label(if reconcile { "Check saved result" } else if ready { "Delete permanently" } else { "Review again" })
                        .with_variant(if ready && !reconcile { ButtonVariant::Danger } else { ButtonVariant::Primary }).disabled(data.busy)
                        .on_click(move |_, _, cx| submit.update(cx, |this, cx| {
                            let data = submit_state.read(cx);
                            if data.reconcile || ready {
                                let command = if data.reconcile { GuiIntent::ReconcileHistoryDelete { operation: data.operation } } else { GuiIntent::ConfirmHistoryDelete { operation: data.operation } };
                                if this.queue_gui_intent(command, cx) { submit_state.update(cx, |state, cx| { state.busy = true; cx.notify(); }); }
                            } else { this.review_history_delete(&submit_state, cx); }
                        }))))
                .on_close(move |_, _, cx| discard.update(cx, |this, cx| this.cancel_history_delete(&discard_state, cx)))
        });
    }

    fn review_history_delete(
        &mut self,
        state: &Entity<HistoryDeleteReview>,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy {
            return;
        }
        let operation = uuid::Uuid::new_v4();
        let intent = GuiIntent::PrepareHistoryDelete {
            operation,
            workspace: data.workspace,
            scope: data.scope.clone(),
            include_starred: data.include_starred,
        };
        if self.queue_gui_intent(intent, cx) {
            state.update(cx, |data, cx| {
                data.operation = operation;
                data.summary = None;
                data.busy = true;
                data.error = None;
                cx.notify();
            });
        }
    }

    fn cancel_history_delete(
        &mut self,
        state: &Entity<HistoryDeleteReview>,
        cx: &mut Context<Self>,
    ) {
        if self.right_panel.history_browser.deletion.as_ref() != Some(state) {
            return;
        }
        self.queue_gui_intent(
            GuiIntent::CancelHistoryDelete {
                operation: state.read(cx).operation,
            },
            cx,
        );
        self.right_panel.history_browser.deletion = None;
    }

    pub(super) fn apply_history_delete_review(
        &mut self,
        operation: uuid::Uuid,
        result: Result<(HistoryDeleteSummary, bool), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .right_panel
            .history_browser
            .deletion
            .clone()
            .filter(|state| state.read(cx).operation == operation)
        else {
            return;
        };
        state.update(cx, |data, cx| {
            data.busy = false;
            match result {
                Ok((summary, reconcile)) => {
                    data.include_starred = summary.include_starred;
                    data.summary = Some(summary);
                    data.reconcile = reconcile;
                }
                Err(error) => data.error = Some(error),
            }
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn apply_history_delete_result(
        &mut self,
        operation: uuid::Uuid,
        result: Result<HistoryDeleteResolution, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .right_panel
            .history_browser
            .deletion
            .clone()
            .filter(|state| state.read(cx).operation == operation)
        else {
            return;
        };
        match result {
            Ok(HistoryDeleteResolution::Deleted) => {
                self.right_panel.history_browser.deletion = None;
                command_admission::defer_window_operation(self.window_handle, cx, |window, cx| window.close_dialog(cx));
                self.reset_history_page(cx);
                self.set_local_toast_message("Reviewed History entries deleted; requests and drafts unchanged", cx);
            }
            result => state.update(cx, |data, cx| {
                data.busy = false;
                data.reconcile = result.is_err();
                data.summary = None;
                data.error = Some(match result {
                    Ok(HistoryDeleteResolution::Unchanged) => "Reviewed entries are unchanged. Review current History before another deletion.".into(),
                    Ok(_) => "History changed since review. The old plan was discarded; review current entries before another deletion.".into(),
                    Err(error) => format!("{error}. Check the saved result before retrying."),
                });
                cx.notify();
            }),
        }
        cx.notify();
    }
}
