//! Read-only local inspection; opening feedback must never retry an operation.
use super::*;
use gpui_kit::component::{
    dialog::{DialogClose, DialogFooter},
    label::Label,
    text::TextView,
};

impl RustmanAppView {
    pub(super) fn open_status_details(&self, message: String, cx: &mut Context<Self>) {
        let mut end = message.len().min(64 * 1024);
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        let limited = end < message.len();
        let preview: SharedString = markdown_code_block("text", &message[..end]).into();
        let id = ElementId::Name(format!("operation-details-{}", uuid::Uuid::new_v4()).into());
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(700.));
            layout.frame(dialog).title(tr("Operation details"))
                .child(Label::new("Read only. This message may contain paths or peer-provided private content. Review it before sharing.").text_sm().whitespace_normal())
                .child(layout.pane(px(320.)).child(TextView::markdown(id.clone(), preview.clone()).selectable(true).scrollable(true)))
                .when(limited, |dialog| dialog.child(Label::new("Preview limited to 64 KiB. Copy includes the complete retained message.").text_xs().whitespace_normal()))
                .footer(DialogFooter::new()
                    .child(Button::new("copy-operation-details").label(tr("Copy message")).icon(IconName::Copy)
                        .on_click({ let message = message.clone(); move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(message.clone())) }))
                    .child(DialogClose::new().child(Button::new("close-operation-details").label(tr("Close")))))
        });
    }
}
