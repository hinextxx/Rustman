//! Frozen transport bytes; decoding never changes the response or request.
use super::*;
use gpui_kit::component::{select::SelectEvent, text::TextView};
use rustman_application::http_execution::{BinaryDecoding, HttpBinaryBody};

struct BinaryPane {
    body: HttpBinaryBody,
    encoding: Entity<SelectState<SearchableVec<String>>>,
    preview: SharedString,
    text: String,
    notice: String,
    revision: u64,
}

impl BinaryPane {
    fn decode(&mut self, mode: BinaryDecoding, cx: &mut Context<Self>) {
        match self.body.preview(mode) {
            Ok(preview) => {
                self.notice = format!("Preview: {} of {} transport-body bytes. Copy copies only this preview.", preview.shown_bytes, preview.total_bytes);
                self.text = preview.text;
                self.preview = markdown_code_block("text", &self.text).into();
            }
            Err(error) => {
                self.notice = error.into();
                self.text.clear();
                self.preview = SharedString::default();
            }
        }
        self.revision = self.revision.wrapping_add(1);
        cx.notify();
    }
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn binary_preview_notice(cx: &App) -> impl IntoElement {
        div().px_3().py_1().text_xs().text_color(cx.theme().muted_foreground)
            .child("Hex preview of up to 4096 bytes. Search/Copy use this preview only. Download exports all retained transport-body bytes, not a wire capture.")
    }

    pub(in crate::gui::views::app_view) fn open_binary_response(&mut self, cx: &mut Context<Self>) {
        let Some(body) = self.rest.binary_response.clone() else {
            self.set_local_error_message("No retained binary response", cx);
            return;
        };
        let owner = cx.entity();
        cx.defer(move |cx| owner.update(cx, |view, cx| {
            let pane = cx.update_window(view.window_handle, |_, window, cx| {
                let encoding = cx.new(|cx| SelectState::new(
                    SearchableVec::new(vec!["Hex".into(), "Base64".into(), "UTF-8 (strict)".into()]),
                    Some(IndexPath::default()), window, cx));
                cx.new(|cx| {
                    cx.subscribe_in(&encoding, window, |this: &mut BinaryPane, _, event: &SelectEvent<SearchableVec<String>>, _, cx| {
                        let SelectEvent::Confirm(value) = event;
                        let mode = match value.as_deref() { Some("Base64") => BinaryDecoding::Base64, Some("UTF-8 (strict)") => BinaryDecoding::Utf8, _ => BinaryDecoding::Hex };
                        this.decode(mode, cx);
                    }).detach();
                    let mut pane = BinaryPane { body, encoding, preview: SharedString::default(), text: String::new(), notice: String::new(), revision: 0 };
                    pane.decode(BinaryDecoding::Hex, cx);
                    pane
                })
            });
            let pane = match pane { Ok(pane) => pane, Err(error) => { view.set_local_error_message(error.to_string(), cx); return; } };
            let identity = uuid::Uuid::new_v4();
            let owner = cx.entity();
            view.open_deferred_dialog(cx, move |dialog, window, cx| {
                let data = pane.read(cx);
                let copy = pane.clone();
                let download = data.body.clone();
                let owner = owner.clone();
                let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(860.));
                layout.frame(dialog).title(tr("Frozen binary response"))
                    .child(format!("{} | {} bytes | in-memory snapshot", data.body.media_type(), data.body.received_bytes()))
                    .child("Body bytes may already be decompressed by the HTTP transport. No decoding is implicit. UTF-8 validates the complete retained body; Base64 encodes the displayed prefix only.")
                    .child(h_flex().gap_2()
                        .child(Select::new(&data.encoding).w(px(190.)))
                        .child(Button::new("copy-byte-preview").label(tr("Copy displayed preview")).on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.read(cx).text.clone()));
                        }))
                        .child(Button::new("download-exact-bytes").label(tr("Download exact bytes")).on_click(move |_, _, cx| {
                            owner.update(cx, |view, cx| match download.bytes() {
                                Ok(bytes) => view.prompt_write_bytes_file(bytes.to_vec(), "rustman-response.bin".into(), "download", "response bytes", cx),
                                Err(error) => view.set_local_error_message(error, cx),
                            });
                        })))
                    .child(data.notice.clone())
                    .child(layout.pane(px(350.)).child(TextView::markdown(
                        ElementId::Name(format!("binary-{identity}-{}", data.revision).into()), data.preview.clone()
                    ).scrollable(true).selectable(true)))
            });
        }));
    }
}
