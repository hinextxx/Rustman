use super::*;
use gpui_kit::component::text::TextView;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn open_http_execution_details(&mut self, cx: &mut Context<Self>) {
        let Some(attempt) = self.snapshot.response.http_attempt.clone()
            .filter(|attempt| attempt.request_id.to_string() == self.rest.active_request_id) else {
                self.set_local_toast_message("No retained prepared attempt for this request. Send a valid HTTP request first; preparation failures and evicted responses have no execution details.", cx);
                return;
            };
        let text: SharedString = markdown_code_block("text", &attempt.text()).into();
        let id = ElementId::Name(format!("http-attempt-{}", attempt.execution_id).into());
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(800.));
            layout.frame(dialog).title(tr("HTTP execution details"))
                .child("Frozen prepared metadata, not the current editor. Sensitive values are withheld. Session only; no replay or persistence.")
                .child(layout.pane(px(450.)).child(TextView::markdown(id.clone(), text.clone()).selectable(true).scrollable(true)))
        });
    }
}
