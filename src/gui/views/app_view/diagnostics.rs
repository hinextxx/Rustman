use super::common::default_dialog_directory;
use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, text::TextView};
use rustman_application::diagnostics::DiagnosticSnapshot;
impl RustmanAppView {
    pub(super) fn open_diagnostic_preview(
        &mut self,
        snapshot: DiagnosticSnapshot,
        cx: &mut Context<Self>,
    ) {
        let content = match snapshot.encode() {
            Ok(c) => c,
            Err(e) => {
                self.set_local_error_message(e, cx);
                return;
            }
        };
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let view = view.clone(); let content = content.clone(); let export = snapshot.clone();
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            layout.frame(dialog).title(tr("Diagnostic export preview"))
                .child("This is the complete file. Counts and typed categories only; no payloads, names, credentials, paths or raw logs. Nothing is uploaded.")
                .child(layout.pane(px(420.)).child(TextView::markdown("diagnostic-snapshot", format!("```json\n{content}\n```"))
                    .scrollable(true).selectable(true)))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Choose destination")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| { view.update(cx, |this,cx| this.save_diagnostic_preview(export.clone(), cx)); true })
        });
    }
    fn save_diagnostic_preview(&mut self, snapshot: DiagnosticSnapshot, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_new_path(
            &default_dialog_directory(),
            Some("rustman-diagnostics.json"),
        );
        cx.spawn(async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_toast_message("Diagnostic export canceled", cx)
                    });
                    return;
                }
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_error_message("Could not choose diagnostic destination", cx)
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this,cx| {
                this.queue_gui_intent(GuiIntent::ExportDiagnostics { snapshot, path }, cx);
            });
        })
        .detach();
    }
}
