//! Shared, session-only presentation controls for byte-stream clients.
use super::*;
use gpui_kit::component::{
    input::Input, select::Select, v_virtual_list, VirtualListScrollHandle, WindowExt,
};
use rustman_application::sockets::{SocketEncoding, SocketEncodingExt};
use rustman_application::stream_view::{ReceiveMode, StreamView, TextEnding};
use std::rc::Rc;

pub(super) struct StreamTools {
    mode: Entity<SelectState<SearchableVec<&'static str>>>,
    length: Entity<InputState>,
    ending: Entity<SelectState<SearchableVec<&'static str>>>,
    view: StreamView,
    active_ending: TextEnding,
    active: bool,
    reset_inputs: bool,
    status: String,
    scroll: VirtualListScrollHandle,
}
impl StreamTools {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mode = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec![
                    "Raw only",
                    "LF delimiter",
                    "CR delimiter",
                    "NUL delimiter",
                    "Fixed length",
                ]),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        let ending = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["None", "LF", "CR", "CRLF"]),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        Self {
            mode,
            length: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value("8")
                    .localized_placeholder("Bytes per frame", window, cx)
            }),
            ending,
            view: StreamView::default(),
            active_ending: TextEnding::None,
            active: false,
            reset_inputs: false,
            status: "Raw traffic is unchanged. No send suffix.".into(),
            scroll: VirtualListScrollHandle::new(),
        }
    }
    pub(super) fn begin(&mut self, cx: &mut Context<Self>) {
        self.view.begin();
        self.active = true;
        self.status = "New connection: receive view cleared".into();
        cx.notify();
    }
    pub(super) fn end(&mut self, cx: &mut Context<Self>) {
        self.view.end();
        self.active = false;
        self.status = "Disconnected: incomplete bytes discarded, complete views retained".into();
        cx.notify();
    }
    pub(super) fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if self.active {
            self.view.feed(bytes);
            cx.notify();
        }
    }
    pub(super) fn reset_request(&mut self, cx: &mut Context<Self>) {
        self.view = StreamView::default();
        self.active_ending = TextEnding::None;
        self.active = false;
        self.reset_inputs = true;
        self.status = "Request changed: raw view and no send suffix restored".into();
        cx.notify();
    }
    pub(super) fn apply_ending(
        &self,
        operation: &mut ProtocolOperation,
        text: bool,
    ) -> Result<(), &'static str> {
        match operation {
            ProtocolOperation::TcpSend { payload } => self.active_ending.append(
                payload,
                text,
                rustman_application::protocol::MAX_TCP_SEND_BYTES,
            ),
            ProtocolOperation::SerialSend { payload } => self.active_ending.append(
                payload,
                text,
                rustman_application::protocol::MAX_SERIAL_SEND_BYTES,
            ),
            _ => Err("Stream suffixes support TCP and serial only"),
        }
    }
    pub(super) fn label(&self) -> String {
        format!(
            "Stream view / suffix {}",
            match self.active_ending {
                TextEnding::None => "None",
                TextEnding::Lf => "LF",
                TextEnding::Cr => "CR",
                TextEnding::CrLf => "CRLF",
            }
        )
    }
    fn apply(&mut self, cx: &mut Context<Self>) {
        let mode = match self
            .mode
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or("Raw only")
        {
            "LF delimiter" => ReceiveMode::Delimiter(b'\n'),
            "CR delimiter" => ReceiveMode::Delimiter(b'\r'),
            "NUL delimiter" => ReceiveMode::Delimiter(0),
            "Fixed length" => match self.length.read(cx).value().trim().parse() {
                Ok(size) => ReceiveMode::Fixed(size),
                Err(_) => {
                    self.status = "Fixed length requires 1-8192 bytes".into();
                    cx.notify();
                    return;
                }
            },
            _ => ReceiveMode::Raw,
        };
        if let Err(error) = self.view.configure(mode) {
            self.status = error.into();
            cx.notify();
            return;
        }
        self.active_ending = match self.ending.read(cx).selected_value().copied() {
            Some("LF") => TextEnding::Lf,
            Some("CR") => TextEnding::Cr,
            Some("CRLF") => TextEnding::CrLf,
            _ => TextEnding::None,
        };
        self.status =
            "Applied to future bytes only; previous framed views cleared. Nothing sent.".into();
        cx.notify();
    }
}

pub(super) fn open(tools: Entity<StreamTools>, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    super::command_admission::defer_window_operation(handle, cx, move |window, cx| {
        window.open_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(850.));
            layout.frame(dialog).title(tr("Byte stream presentation"))
                .child("Session-only settings, not saved with the request. Raw logs remain unchanged. Delimiters are single bytes and omitted from views; CRLF is not a combined receive delimiter. Fixed alignment starts at the next byte after Apply, not an inferred protocol boundary.")
                .child(layout.pane(px(380.)).child(tools.clone()))
        });
    });
}

impl Render for StreamTools {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.reset_inputs) {
            self.mode.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::default()), window, cx)
            });
            self.ending.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::default()), window, cx)
            });
        }
        let count = self.view.frames().len();
        v_flex().size_full().min_h_0().gap_2()
            .child(h_flex().gap_2().flex_shrink_0()
                .child(ui_layout::fixed_form_control(px(180.)).child(Select::new(&self.mode).w_full()))
                .child(div().w(px(120.)).child(Input::new(&self.length)))
                .child(tr("Send suffix"))
                .child(ui_layout::fixed_form_control(px(100.)).child(Select::new(&self.ending).w_full()))
                .child(Button::new("apply-stream-view").label(tr("Apply")).on_click(cx.listener(|this, _, _, cx| this.apply(cx)))))
            .child(self.status.clone())
            .child(format!("Complete: {} | retained: {} | evicted: {} | oversized: {} | pending: {} B | incomplete discarded: {} B", self.view.completed, count, self.view.evicted, self.view.oversized, self.view.pending_bytes(), self.view.incomplete_discarded))
            .child("View bounds: 8192 B/frame, 128 frames, 256 KiB. Oversized delimited frames are discarded through the next delimiter. Hex sends require suffix None. The suffix is appended exactly once per Send, even if text already has a line ending.")
            .child(if count == 0 {
                div().flex_1().min_h_0().flex().items_center().justify_center().child(if self.view.mode() == ReceiveMode::Raw { "Raw mode: use the original traffic log" } else { "Waiting for complete frames after Apply" }).into_any_element()
            } else {
                v_flex().flex_1().min_h_0().overflow_hidden().child(v_virtual_list(cx.entity(), "stream-view-frames", Rc::new(vec![size(px(0.), px(64.)); count]),
                    |this, range, _, _| range.filter_map(|index| {
                        let bytes = this.view.frames().get(index)?;
                        let hex = SocketEncoding::Hex.display(bytes);
                        let preview = SocketEncoding::Hex.display(&bytes[..bytes.len().min(256)]);
                        Some(v_flex().h(px(64.)).min_w_0().overflow_hidden().p_2()
                            .child(h_flex().child(div().flex_1().child(format!("Frame {} | {} B | Hex{}", this.view.completed.saturating_sub(this.view.frames().len() as u64) + index as u64 + 1, bytes.len(), if bytes.len() > 256 { " preview truncated" } else { "" })))
                                .child(Button::new(("copy-stream-frame", index)).label(tr("Copy Hex")).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(hex.clone())))))
                            .child(preview).into_any_element())
                    }).collect()).track_scroll(&self.scroll)).vertical_scrollbar(&self.scroll).into_any_element()
            })
    }
}
