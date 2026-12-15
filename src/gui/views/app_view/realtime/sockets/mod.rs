use gpui_kit::component::input::EditorState;
use super::*;
use gpui_kit::component::{
    input::InputEvent,
    select::{Select, SelectEvent},
    Disableable, Sizable, VirtualListScrollHandle,
};
use rustman_application::{
    protocol::{ExecutionId, ExecutionOutcome},
    sockets::{
        prepare_socket_connection, prepare_socket_operation, SocketDraft, SocketEncoding,
        SocketEncodingExt,
    },
};

mod requests;

const LOG_BYTE_LIMIT: usize = 2 * 1024 * 1024;
const LOG_ROW_LIMIT: usize = 256;

pub(in crate::gui::views::app_view) struct SocketLog {
    pub view: RealtimeLogEntry,
    pub(in crate::gui::views::app_view) bytes: Option<Vec<u8>>,
}

pub(in crate::gui::views::app_view) struct SocketViewState {
    id: SessionId,
    stream_tools: Entity<crate::gui::views::app_view::stream_tools::StreamTools>,
    pub request_id: Option<String>,
    pub preferred_request_id: Option<String>,
    submitted: SocketDraft,
    creating: Option<(Vec<String>, bool)>,
    pub state: ConnectionState,
    pub address: Entity<InputState>,
    bind: Entity<InputState>,
    timeout: Entity<InputState>,
    payload: Entity<EditorState>,
    encoding: Entity<SelectState<SearchableVec<&'static str>>>,
    pub logs: VecDeque<SocketLog>,
    scroll: VirtualListScrollHandle,
    follow: bool,
    tx: u64,
    rx: u64,
    pending: Option<(ExecutionId, Vec<u8>, String)>,
    status: String,
    connected_address: String,
}

impl SocketViewState {
    pub(in crate::gui::views::app_view) fn receive_diagnostics(&self) -> (u64, usize, usize) {
        let bytes = self
            .logs
            .iter()
            .map(|entry| entry.bytes.as_ref().map_or(0, Vec::len) + entry.view.message.len())
            .sum();
        (self.rx, self.logs.len(), bytes)
    }

    pub fn new(
        udp: bool,
        draft: SocketDraft,
        preferred_request_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Self {
        let submitted = draft.clone();
        let address = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(if udp { "127.0.0.1:9000" } else { "host:port or tcps://host:port" })
                .default_value(draft.address)
        });
        let bind = cx.new(|cx| InputState::new(window, cx).default_value(draft.bind));
        let timeout = cx.new(|cx| InputState::new(window, cx).default_value(draft.timeout_ms));
        let payload = cx.new(|cx| {
            EditorState::new(window, cx).language("text")
                .default_value(draft.payload)
        });
        let encoding = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["Text", "Hex"]),
                Some(IndexPath::default().row(usize::from(draft.encoding == SocketEncoding::Hex))),
                window,
                cx,
            )
        });
        for input in [&address, &bind, &timeout] {
            cx.subscribe(input, move |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.socket_input_changed(udp, cx);
                }
            })
            .detach();
        }
        cx.subscribe(&payload, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.socket_input_changed(udp, cx);
            }
        }).detach();
        cx.subscribe(
            &encoding,
            move |this, _, _: &SelectEvent<SearchableVec<&'static str>>, cx| {
                this.socket_input_changed(udp, cx);
                cx.notify();
            },
        )
        .detach();
        let stream_tools = cx.new(|cx| crate::gui::views::app_view::stream_tools::StreamTools::new(window, cx));
        cx.observe(&stream_tools, |_, _, cx| cx.notify()).detach();
        Self {
            stream_tools,
            request_id: None,
            preferred_request_id,
            submitted,
            connected_address: String::new(),
            creating: None,
            id: SessionId::new(if udp { "realtime-udp" } else { "realtime-tcp" })
                .expect("static socket session id"),
            state: ConnectionState::Disconnected,
            address,
            bind,
            timeout,
            payload,
            encoding,
            logs: VecDeque::new(),
            scroll: VirtualListScrollHandle::new(),
            follow: true,
            tx: 0,
            rx: 0,
            pending: None,
            status: if udp { "Not listening" } else { "Disconnected" }.into(),
        }
    }

    pub(in crate::gui::views::app_view) fn replace_payload(&self, text: String, window: &mut Window, cx: &mut Context<RustmanAppView>) {
        self.encoding.update(cx, |state, cx| state.set_selected_index(Some(IndexPath::default().row(1)), window, cx));
        self.payload.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    fn encoding(&self, cx: &App) -> SocketEncoding {
        if self.encoding.read(cx).selected_value() == Some(&"Hex") {
            SocketEncoding::Hex
        } else {
            SocketEncoding::Text
        }
    }

    pub fn draft(&self, cx: &App) -> SocketDraft {
        SocketDraft {
            tls_profile: self.submitted.tls_profile.clone(),
            address: self.address.read(cx).value().to_string(),
            bind: self.bind.read(cx).value().to_string(),
            timeout_ms: self.timeout.read(cx).value().to_string(),
            payload: self.payload.read(cx).value().to_string(),
            encoding: self.encoding(cx),
        }
    }

    fn append(&mut self, source: &str, message: String, bytes: Option<Vec<u8>>) {
        self.logs.push_back(SocketLog {
            view: RealtimeLogEntry {
                time: chrono::Local::now().format("%H:%M:%S").to_string(),
                source: source.into(),
                message,
                destination: None,
                expanded: false,
            },
            bytes,
        });
        trim_socket_logs(&mut self.logs);
        if self.follow {
            // Use the new row index; the previous frame's measured count can lag reception.
            self.scroll
                .scroll_to_item(self.logs.len().saturating_sub(1), gpui_kit::ScrollStrategy::Top);
        }
    }
}

fn trim_socket_logs(logs: &mut VecDeque<SocketLog>) {
    while logs.len() > LOG_ROW_LIMIT
        || logs
            .iter()
            .map(|entry| entry.bytes.as_ref().map_or(0, Vec::len) + entry.view.message.len())
            .sum::<usize>()
            > LOG_BYTE_LIMIT
    {
        logs.pop_front();
    }
}

fn socket_status(udp: bool, state: ConnectionState) -> &'static str {
    match state {
        ConnectionState::Disconnected => {
            if udp {
                "Not listening"
            } else {
                "Disconnected"
            }
        }
        ConnectionState::Connecting => {
            if udp {
                "Binding local socket..."
            } else {
                "Connecting..."
            }
        }
        ConnectionState::Connected => {
            if udp {
                "Listening locally; peer delivery is not acknowledged"
            } else {
                "Connected; RX entries are stream fragments"
            }
        }
        ConnectionState::Disconnecting => "Stopping...",
        ConnectionState::Reconnecting => "Reconnecting...",
    }
}

fn socket_button_label(udp: bool, state: ConnectionState) -> &'static str {
    match state {
        ConnectionState::Disconnected => {
            if udp {
                "Start listening"
            } else {
                "Connect"
            }
        }
        ConnectionState::Connecting => "Cancel",
        ConnectionState::Disconnecting => "Stopping...",
        _ => {
            if udp {
                "Stop listening"
            } else {
                "Disconnect"
            }
        }
    }
}

mod actions;
mod view;
