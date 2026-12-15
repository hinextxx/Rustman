use super::*;
use gpui_kit::component::label::Label;

impl PointListsView {
    pub(super) fn prepare_write_preview(&mut self, preview: PointWritePreview, target: Option<(String, String)>, cx: &mut Context<Self>) {
        self.preview_revision = self.scope_revision;
        self.preview_target = target;
        self.message = "Preview only. Review raw values, then confirm one write; no retry or rollback.".into();
        self.preview = Some(preview);
        self.refresh(cx);
    }
    pub(super) fn render_write_preview(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex().w_full().min_w_0().gap_1()
            .child(div().id("typed-write-details").max_h(px(90.)).overflow_y_scrollbar()
                .child(Label::new(self.preview.as_ref().map(|p| p.description.clone()).unwrap_or_default()).whitespace_normal().text_xs()))
            .child(h_flex().gap_2()
                .child(Button::new("point-write-confirm").small().primary().label(tr("Confirm write"))
                    .disabled(self.writing || self.running || self.has_cell_edit(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.confirm_preview(cx))))
                .child(Button::new("point-write-cancel").small().label(tr("Dismiss"))
                    .on_click(cx.listener(|this, _, _, cx| {this.preview=None;this.preview_target=None;this.refresh(cx);}))))
    }
    fn confirm_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview_revision != self.scope_revision || self.connected.as_ref() != Some(&self.protocol)
            || self.running || self.writing || self.has_cell_edit(cx) {
            self.message = "Preview scope changed. Dismiss it and preview against the current connection.".into();
            cx.notify(); return;
        }
        let Some(preview) = self.preview.take() else { return; };
        self.cancel.cancel(); self.cancel = Default::default();
        let run_id = uuid::Uuid::new_v4().to_string(); self.run_id = Some(run_id.clone());
        self.writing = true; self.write_target = self.preview_target.take();
        if let Some(target) = &self.write_target { self.write_feedback.insert(target.clone(), "Pending; no retry".into()); }
        cx.emit(PointListEvent::Command(Box::new(IndustrialCommand::WritePoint {
            protocol:self.protocol.clone(), run_id, preview, cancel:self.cancel.clone(),
        })));
        self.message = "Writing once; read-back does not establish physical actuation. No automatic retry.".into();
        self.refresh(cx);
    }
}
