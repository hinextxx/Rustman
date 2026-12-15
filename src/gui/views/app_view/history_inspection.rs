//! Inspect stored inputs locally without restoring an editor or contacting a peer.
use super::*;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::component::{WindowExt as _, label::Label, text::TextView};
use rustman_application::{catalog::Versioned, domain::history::HistoryEntry};

pub(super) struct HistoryInspection {
    pub(super) operation: uuid::Uuid,
    pub(super) record: Option<std::sync::Arc<Versioned<HistoryEntry>>>,
    pub(super) reusing: bool,
    preview: SharedString,
    endpoint: String,
    truncated: bool,
    pub(super) error: Option<String>,
}

impl RustmanAppView {
    pub(super) fn open_history_inspection(&mut self, history_id: String, cx: &mut Context<Self>) {
        let operation = uuid::Uuid::new_v4();
        if !self.queue_gui_intent(
            GuiIntent::InspectHistory {
                operation,
                history_id: history_id.clone(),
            },
            cx,
        ) {
            return;
        }
        let endpoint = self
            .right_panel
            .history_browser
            .page
            .items
            .iter()
            .find(|row| row.id.to_string() == history_id)
            .map(|row| format!("{} | {}", row.method, row.endpoint))
            .unwrap_or_default();
        let state = cx.new(|_| HistoryInspection {
            operation,
            record: None,
            reusing: false,
            preview: "".into(),
            endpoint,
            truncated: false,
            error: None,
        });
        self.right_panel.history_browser.inspection = Some(state.clone());
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let inspection = state.read(cx);
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(780.));
            let mut body = layout.content().gap_2();
            if let Some(record) = &inspection.record {
                let entry = &record.value;
                let timestamp = chrono::DateTime::from_timestamp_millis(entry.created_at_ms)
                    .map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S%.3f %:z").to_string())
                    .unwrap_or_else(|| format!("{} ms since epoch", entry.created_at_ms));
                body = body.child(Label::new(entry.request.name.clone()).font_bold().whitespace_normal())
                    .child(Label::new(inspection.endpoint.clone()).text_sm().whitespace_normal())
                    .child(Label::new(format!("{timestamp} | {} | {}", entry.status_text.as_deref().unwrap_or("Outcome not recorded"), entry.duration_text.as_deref().unwrap_or("Duration not recorded"))).text_sm().whitespace_normal());
            } else if inspection.error.is_none() { body = body.child(tr("Loading saved inputs...")); }
            if let Some(error) = &inspection.error { body = body.child(Label::new(error.clone()).text_color(cx.theme().danger).whitespace_normal()); }
            let close = owner.clone();
            let closed = owner.clone();
            let reuse = owner.clone();
            let reuse_state = state.clone();
            let supported = inspection.record.as_ref().is_some_and(|r| !matches!(r.value.request.protocol, rustman_application::domain::request::ProtocolDefinition::Industrial(_)));
            layout.frame(dialog).title(tr("History details"))
                .close_button(!inspection.reusing).keyboard(!inspection.reusing)
                .child(layout.scrolling_form(px(80.)).child(body))
                .child(Label::new("Read only: saved inputs, not the resolved wire request. No response body was retained. This preview may contain sensitive values.").text_sm().whitespace_normal())
                .child(layout.pane(px(300.)).child(TextView::markdown(ElementId::Name(format!("history-inputs-{operation}").into()), inspection.preview.clone()).scrollable(true).selectable(true)))
                .when(inspection.truncated, |dialog| dialog.child(Label::new("Preview limited to 64 KiB; the complete saved definition is unchanged.").text_xs()))
                .child(Label::new("Open as new request creates an unsaved draft only. Session credentials stay inactive. A later Send uses the current environment and may run saved scripts.").text_sm().whitespace_normal())
                .child(h_flex().justify_end().gap_2().child(Button::new("history-inspection-close").label(tr("Close")).disabled(inspection.reusing).on_click(move |_, window, cx| {
                    close.update(cx, |this, _| this.right_panel.history_browser.inspection = None);
                    window.close_dialog(cx);
                })).child(Button::new("history-open-new").primary().label(if inspection.reusing { "Creating draft..." } else { "Open as new request" })
                    .disabled(!supported || inspection.reusing || inspection.error.is_some())
                    .tooltip(if supported { "Create a new draft without sending or connecting" } else { "Wait for details; industrial history has no saved client editor mapping" })
                    .on_click(move |_, _, cx| reuse.update(cx, |this, cx| this.reuse_inspected_history(&reuse_state, cx)))))
                .on_close(move |_, _, cx| closed.update(cx, |this, _| this.right_panel.history_browser.inspection = None))
        });
    }

    pub(super) fn apply_history_detail(
        &mut self,
        operation: uuid::Uuid,
        result: Result<std::sync::Arc<Versioned<HistoryEntry>>, String>,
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
        state.update(cx, |inspection, cx| {
            match result {
                Ok(record) => match serde_json::to_string_pretty(&record.value.request) {
                    Ok(text) => {
                        let mut end = text.len().min(64 * 1024);
                        while !text.is_char_boundary(end) {
                            end -= 1;
                        }
                        inspection.truncated = end < text.len();
                        inspection.preview = markdown_code_block("json", &text[..end]).into();
                        inspection.record = Some(record);
                    }
                    Err(_) => inspection.error = Some("Saved inputs could not be displayed".into()),
                },
                Err(error) => inspection.error = Some(error),
            }
            cx.notify();
        });
        cx.notify();
    }
}
