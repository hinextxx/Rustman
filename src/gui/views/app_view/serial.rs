//! Raw serial presentation; application sessions own device lifecycle.
use super::*;
use gpui_kit::component::{
    input::{Editor, EditorState, Input},
    select::Select,
    Disableable,
};
use rustman_application::domain::request::ProtocolDefinition;
use rustman_application::{
    protocol::{ExecutionId, ExecutionOutcome},
    serial::{serial_connection, serial_operation, FlowControl, Parity, SerialConfig, SerialDraft},
    sockets::{SocketEncoding, SocketEncodingExt},
};
mod view;
mod traffic;
pub(super) struct TrafficExport { pub bytes: Vec<u8>, pub filename: String }
impl EventEmitter<TrafficExport> for SerialWorkspace {}
pub(super) struct TrafficInspect(pub std::sync::Arc<crate::gui::traffic::frozen::FrozenTraffic>);
impl EventEmitter<TrafficInspect> for SerialWorkspace {}

type Choice = Entity<SelectState<SearchableVec<&'static str>>>;

pub(super) struct SerialWorkspace {
    stream_tools: Entity<super::stream_tools::StreamTools>,
    sessions: NetworkSessions,
    tx: GuiIntentSender,
    session: SessionId,
    id: Option<String>,
    observed: Option<String>,
    preferred: Option<String>,
    baseline: Option<(String, SerialDraft)>,
    creating: bool,
    pending_input: Option<(String, SerialDraft)>,
    saving: bool,
    save_pending: Option<(uuid::Uuid, String, SerialDraft)>,
    state: ConnectionState,
    pending: Option<(ExecutionId, Vec<u8>)>,
    name: Entity<InputState>,
    pub(super) device: Entity<InputState>,
    baud: Entity<InputState>,
    timeout: Entity<InputState>,
    bits: Choice,
    parity: Choice,
    stop: Choice,
    flow: Choice,
    mode: Choice,
    encoding: Choice,
    payload: Entity<EditorState>,
    logs: VecDeque<(String, Vec<u8>)>,
    filter: super::traffic_inspection::TrafficFilter,
    log_scroll: gpui_kit::component::VirtualListScrollHandle,
    follow: bool,
    tx_bytes: u64,
    rx_bytes: u64,
    failed: bool,
    status: String,
}
fn choice(
    values: Vec<&'static str>,
    row: usize,
    window: &mut Window,
    cx: &mut Context<SerialWorkspace>,
) -> Choice {
    let state = cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(values),
            Some(IndexPath::default().row(row)),
            window,
            cx,
        )
    });
    cx.subscribe(
        &state,
        |_, _, _: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>, cx| {
            cx.notify()
        },
    )
    .detach();
    state
}
impl SerialWorkspace {
    pub(super) fn example_payload(&self, cx: &App) -> Result<rustman_application::captured_payload::CapturedPayload, String> {
        if self.busy() { return Err("Disconnect Serial before editing payload examples".into()); }
        let payload = rustman_application::captured_payload::CapturedPayload {
            kind: rustman_application::captured_payload::CapturedKind::Serial,
            bytes: self.encoding(cx).decode(self.payload.read(cx).value().as_ref()).map_err(|e| e.user_message())?,
        };
        payload.validate()?;
        Ok(payload)
    }
    pub(super) fn replace_payload(&mut self, payload: &rustman_application::captured_payload::CapturedPayload, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.busy() || payload.kind != rustman_application::captured_payload::CapturedKind::Serial {
            return Err("Serial is busy or the captured payload belongs to another protocol".into());
        }
        payload.validate()?;
        self.encoding.update(cx, |input, cx| input.set_selected_value(&"Hex", window, cx));
        self.payload.update(cx, |input, cx| input.set_value(SocketEncoding::Hex.display(&payload.bytes), window, cx));
        self.status = "Payload replaced; device settings unchanged. Save and Send remain explicit.".into();
        cx.notify();
        Ok(())
    }

    pub(super) fn new(
        sessions: NetworkSessions,
        tx: GuiIntentSender,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stream_tools = cx.new(|cx| super::stream_tools::StreamTools::new(window, cx));
        cx.observe(&stream_tools, |_, _, cx| cx.notify()).detach();
        let view = Self {
            stream_tools,
            sessions,
            tx,
            session: SessionId::new("realtime-serial").expect("static session"),
            id: None,
            observed: None,
            preferred: None,
            baseline: None,
            creating: false,
            pending_input: None,
            saving: false,
            save_pending: None,
            state: ConnectionState::Disconnected,
            pending: None,
            name: cx.new(|cx| InputState::new(window, cx).default_value("Untitled Serial Request")),
            device: cx
                .new(|cx| InputState::new(window, cx).placeholder("/dev/cu.usbserial-... or COM3")),
            baud: cx.new(|cx| InputState::new(window, cx).default_value("9600")),
            timeout: cx.new(|cx| InputState::new(window, cx).default_value("5000")),
            bits: choice(vec!["5", "6", "7", "8"], 3, window, cx),
            parity: choice(vec!["None", "Even", "Odd"], 0, window, cx),
            stop: choice(vec!["1", "2"], 0, window, cx),
            flow: choice(vec!["None", "Software", "Hardware"], 0, window, cx),
            mode: choice(vec!["Native device", "Virtual PTY"], 0, window, cx),
            encoding: choice(vec!["Text", "Hex"], 0, window, cx),
            payload: cx.new(|cx| {
                EditorState::new(window, cx).localized_placeholder("Bytes to send; no automatic line ending", window, cx)
            }),
            logs: VecDeque::new(),
            filter: super::traffic_inspection::TrafficFilter::new(window, cx),
            log_scroll: gpui_kit::component::VirtualListScrollHandle::new(),
            follow: true,
            tx_bytes: 0,
            rx_bytes: 0,
            failed: false,
            status: "Disconnected".into(),
        };
        for input in [&view.name, &view.device, &view.baud, &view.timeout] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        cx.observe(&view.payload, |_, _, cx| cx.notify()).detach();
        view
    }
    fn capture(&self, cx: &App) -> Result<SerialDraft, String> {
        let number = |input: &Entity<InputState>| {
            input
                .read(cx)
                .value()
                .trim()
                .parse::<u32>()
                .map_err(|_| "Baud and timeout require whole numbers".to_string())
        };
        let selected = |input: &Choice| input.read(cx).selected_value().copied().unwrap_or("");
        Ok(SerialDraft {
            port: SerialConfig {
                device: self.device.read(cx).value().trim().to_string(),
                baud_rate: number(&self.baud)?,
                data_bits: selected(&self.bits).parse().unwrap_or(8),
                stop_bits: selected(&self.stop).parse().unwrap_or(1),
                parity: match selected(&self.parity) {
                    "Even" => Parity::Even,
                    "Odd" => Parity::Odd,
                    _ => Parity::None,
                },
                flow_control: match selected(&self.flow) {
                    "Hardware" => FlowControl::Hardware,
                    "Software" => FlowControl::Software,
                    _ => FlowControl::None,
                },
                virtual_port: selected(&self.mode) == "Virtual PTY",
            },
            timeout_ms: number(&self.timeout)?,
            payload: self.payload.read(cx).value().to_string(),
            encoding: self.encoding(cx),
        })
    }
    fn encoding(&self, cx: &App) -> SocketEncoding {
        if self.encoding.read(cx).selected_value() == Some(&"Hex") {
            SocketEncoding::Hex
        } else {
            SocketEncoding::Text
        }
    }
    fn fail(&mut self, error: impl Into<String>, cx: &mut Context<Self>) {
        self.status = error.into();
        cx.notify();
    }
    pub(super) fn flush(&self, cx: &Context<Self>) -> Result<(), String> {
        if self.pending_input.is_some()
            || self.saving
            || (self.id.is_none()
                && self.device.read(cx).value().is_empty()
                && self.payload.read(cx).value().is_empty())
        {
            return Ok(());
        }
        self.tx
            .send(GuiIntent::SaveSerialRequest {
                request_id: self.id.clone(),
                name: self.name.read(cx).value().to_string(),
                draft: Box::new(self.capture(cx)?),
            })
            .map_err(|e| e.message().to_string())
    }
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving { return; }
        let draft = match self.capture(cx) {
            Ok(draft) => draft,
            Err(error) => { self.status = error; cx.notify(); return; }
        };
        let operation = uuid::Uuid::new_v4();
        let name = self.name.read(cx).value().to_string();
        let definition = rustman_application::domain::request::RequestDefinition::new(
            name.clone(), ProtocolDefinition::Serial(draft.clone()),
        );
        match self.tx.send(GuiIntent::CommitStandaloneRequest {
            operation, request_id: self.id.clone(), definition: Box::new(definition),
        }) {
            Ok(()) => {
                self.save_pending = Some((operation, name, draft));
                self.saving = true;
                self.status = "Saving request...".into();
            }
            Err(error) => self.status = error.message().into(),
        }
        cx.notify();
    }

    pub(super) fn finish_save(
        &mut self, operation: uuid::Uuid, request_id: Option<String>,
        error: Option<String>, cx: &mut Context<Self>,
    ) {
        if self.save_pending.as_ref().map(|pending| pending.0) != Some(operation) { return; }
        let (_, name, draft) = self.save_pending.take().expect("matched save operation");
        if let Some(id) = request_id {
            self.observed = Some(id.clone());
            self.preferred = Some(id.clone());
            self.id = Some(id);
        }
        self.saving = false;
        if let Some(error) = error { self.status = error; } else {
            self.baseline = Some((name, draft));
            self.status = "Saved request".into();
        }
        cx.notify();
    }

    pub(super) fn new_request(&mut self, name: String, cx: &mut Context<Self>) {
        if self.busy() { return; }
        if let Err(error) = self.flush(cx) { self.fail(error, cx); return; }
        match self.tx.send(GuiIntent::SaveSerialRequest {
            request_id: None, name, draft: Box::default(),
        }) {
            Ok(()) => { self.creating = true; self.status = "Creating Serial draft...".into(); }
            Err(error) => self.status = error.message().into(),
        }
        cx.notify();
    }
    pub(super) fn request_id(&self) -> Option<&String> { self.id.as_ref() }
    pub(super) fn prefer(&mut self, id: Option<String>) { self.preferred = id; }
    pub(super) fn busy(&self) -> bool {
        self.saving || self.creating || self.state != ConnectionState::Disconnected
    }
    pub(super) fn dirty(&self, cx: &App) -> bool {
        if self.pending_input.is_some() { return false; }
        match (&self.baseline, self.capture(cx)) {
            (Some((name, draft)), Ok(current)) => self.name.read(cx).value().as_ref() != name || current != *draft,
            (None, Ok(current)) => current != SerialDraft::default() || self.name.read(cx).value().as_ref() != "Untitled Serial Request",
            (_, Err(_)) => true,
        }
    }
    pub(super) fn rename(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.name.update(cx, |state, cx| state.set_value(name, window, cx));
        self.flush(cx)
    }
    pub(super) fn expect_selection(&mut self) {
        self.observed = None;
    }
    pub(super) fn sync(&mut self, snapshot: &GuiSnapshot, cx: &mut Context<Self>) -> bool {
        // Only the matching save acknowledgment may finish a pending Save.
        if self.saving { return false; }
        let changed = self.observed != snapshot.sidebar.selected_request_id;
        self.observed = snapshot.sidebar.selected_request_id.clone();
        if let Some(error) = &snapshot.status.last_error {
            if self.saving || self.creating {
                self.saving = false;
                self.creating = false;
                self.status = error.clone();
                cx.notify();
            }
        }
        let selected = super::realtime::request_tabs::editor_request(
            snapshot, RealtimeMode::Serial, self.id.as_ref().or(self.preferred.as_ref()), changed,
        );
        if self.creating && selected.is_some_and(|r| Some(&r.id) == self.id.as_ref()) { return false; }
        if let Some(request) = selected {
            if let ProtocolDefinition::Serial(draft) = &request.definition.protocol {
                if self.id.as_ref() != Some(&request.id) || (changed && snapshot.sidebar.selected_request_id.as_ref() == Some(&request.id)) || self.saving {
                    // Assigning an ID to the current draft does not replace its live session.
                    let saving_current_draft = self.saving
                        && self.name.read(cx).value().as_ref() == request.name
                        && self.capture(cx).is_ok_and(|current| current == *draft);
                    if serial_selection_replaces_session(
                        self.id.as_deref(),
                        &request.id,
                        saving_current_draft,
                    ) {
                        self.disconnect(cx);
                        self.session = SessionId::new(format!("serial-{}", uuid::Uuid::new_v4())).expect("bounded session ID");
                        self.state = ConnectionState::Disconnected;
                        self.pending = None;
                        self.stream_tools.update(cx, |view, cx| view.reset_request(cx));
                        self.logs.clear();
                        self.tx_bytes = 0;
                        self.rx_bytes = 0;
                    }
                    let replaces_input = self.id.as_ref() != Some(&request.id) || !self.saving;
                    self.id = Some(request.id.clone());
                    self.preferred = self.id.clone();
                    self.baseline = Some((request.name.clone(), draft.clone()));
                    if replaces_input { self.pending_input = self.baseline.clone(); }
                    self.creating = false;
                    if self.saving {
                        self.status = "Saved".into();
                    }
                    self.saving = false;
                    cx.notify();
                    return snapshot.sidebar.selected_request_id.as_ref() == Some(&request.id);
                }
            }
        }
        if self
            .id
            .as_ref()
            .is_some_and(|id| !snapshot.sidebar.requests.iter().any(|r| &r.id == id))
        {
            self.id = None;
            self.disconnect(cx);
            self.session = SessionId::new(format!("serial-{}", uuid::Uuid::new_v4())).expect("bounded session ID");
            self.state = ConnectionState::Disconnected;
            self.pending = None;
            self.preferred = None;
            self.baseline = None;
            self.pending_input = Some(("Untitled Serial Request".into(), SerialDraft::default()));
            self.stream_tools.update(cx, |view, cx| view.reset_request(cx));
            self.logs.clear(); self.tx_bytes = 0; self.rx_bytes = 0;
            self.status = "Request closed".into();
            cx.notify();
        }
        false
    }
    pub(super) fn disconnect(&mut self, cx: &mut Context<Self>) {
        if self.state == ConnectionState::Disconnected {
            return;
        }
        match self.sessions.send(ProtocolCommand::Disconnect {
            session_id: self.session.clone(),
        }) {
            Ok(()) => {
                self.state = ConnectionState::Disconnecting;
                self.status = "Closing port...".into();
                cx.notify();
            }
            Err(e) => self.fail(e.user_message(), cx),
        }
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.state != ConnectionState::Disconnected {
            self.disconnect(cx);
            return;
        }
        let result = self
            .capture(cx)
            .and_then(|d| serial_connection(&d).map_err(|e| e.user_message()))
            .and_then(|config| {
                self.sessions
                    .send(ProtocolCommand::Connect {
                        session_id: self.session.clone(),
                        config,
                    })
                    .map_err(|e| e.user_message())
            });
        match result {
            Ok(()) => {
                self.failed = false;
                self.state = ConnectionState::Connecting;
                self.status = "Opening port...".into();
                self.stream_tools.update(cx, |view, cx| view.begin(cx));
                self.tx_bytes = 0;
                self.rx_bytes = 0;
                cx.notify();
            }
            Err(e) => self.fail(e, cx),
        }
    }
    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            if let Err(e) = self.sessions.cancel_current_execution(&self.session) {
                self.fail(e.user_message(), cx);
            } else {
                self.failed = true;
                self.status =
                    "Cancel requested; port will close, some bytes may have been sent".into();
                cx.notify();
            }
            return;
        }
        if self.state != ConnectionState::Connected {
            self.fail("Connect the serial port before sending", cx);
            return;
        }
        let mut operation = match self
            .capture(cx)
            .and_then(|d| serial_operation(&d).map_err(|e| e.user_message()))
        {
            Ok(op) => op,
            Err(e) => {
                self.fail(e, cx);
                return;
            }
        };
        if let Err(error) = self.stream_tools.read(cx).apply_ending(&mut operation, self.encoding(cx) == SocketEncoding::Text) {
            self.fail(error, cx); return;
        }
        let ProtocolOperation::SerialSend { payload } = &operation else {
            unreachable!()
        };
        let bytes = payload.clone();
        let execution_id = ExecutionId::new();
        match self.sessions.send(ProtocolCommand::Execute {
            session_id: self.session.clone(),
            execution_id,
            operation,
        }) {
            Ok(()) => {
                self.failed = false;
                self.pending = Some((execution_id, bytes));
                self.status = "Send queued locally; transmission is not confirmed yet".into();
                cx.notify();
            }
            Err(e) => self.fail(e.user_message(), cx),
        }
    }
    fn append(&mut self, direction: &str, bytes: Vec<u8>) {
        self.logs.push_back((
            format!(
                "{} {direction} ({} bytes)",
                chrono::Local::now().format("%H:%M:%S"),
                bytes.len()
            ),
            bytes,
        ));
        trim_logs(&mut self.logs);
        if self.follow { self.log_scroll.scroll_to_item(self.logs.len().saturating_sub(1), gpui_kit::ScrollStrategy::Top); }
    }
    pub(super) fn event(&mut self, event: &ProtocolEvent, cx: &mut Context<Self>) -> bool {
        if let ProtocolEvent::ExecutionEvent { event, .. } = event {
            return self.event(event, cx);
        }
        let owner = match event {
            ProtocolEvent::ConnectionStateChanged { session_id, .. }
            | ProtocolEvent::MessageReceived { session_id, .. }
            | ProtocolEvent::ExecutionFinished { session_id, .. }
            | ProtocolEvent::OperationCompleted { session_id, .. } => Some(session_id),
            ProtocolEvent::Error { session_id, .. } => session_id.as_ref(),
            _ => None,
        };
        if owner != Some(&self.session) {
            return false;
        }
        match event {
            ProtocolEvent::ConnectionStateChanged { state, .. } => {
                self.state = *state;
                if *state == ConnectionState::Disconnected {
                    let unfinished = self.pending.take().is_some();
                    self.stream_tools.update(cx, |view, cx| view.end(cx));
                    if unfinished {
                        self.failed = true;
                        self.status = "Disconnected during send; delivery is unknown. No automatic replay.".into();
                    } else if !self.failed {
                        self.status = "Disconnected".into();
                    }
                } else if *state == ConnectionState::Connected {
                    self.status = "Connected; RX entries are stream fragments".into();
                }
            }
            ProtocolEvent::MessageReceived { payload, .. } => {
                self.rx_bytes = self.rx_bytes.saturating_add(payload.len() as u64);
                self.stream_tools.update(cx, |view, cx| view.feed(payload, cx));
                self.append("RX", payload.clone());
            }
            ProtocolEvent::ExecutionFinished {
                execution_id,
                outcome,
                ..
            } if self
                .pending
                .as_ref()
                .is_some_and(|(id, _)| id == execution_id) =>
            {
                let (_, bytes) = self.pending.take().unwrap();
                if matches!(outcome, ExecutionOutcome::Completed) {
                    self.tx_bytes = self.tx_bytes.saturating_add(bytes.len() as u64);
                    self.append("TX", bytes);
                    self.status = "Sent to OS buffer; remote delivery is not acknowledged".into();
                } else {
                    self.failed = true;
                    self.disconnect(cx);
                    self.status =
                        format!("Send {outcome:?}; port closed, some bytes may have been sent");
                }
            }
            ProtocolEvent::Error { message, .. } => {
                self.failed = true;
                self.status = message.clone();
            }
            _ => {}
        }
        cx.notify();
        true
    }
}

fn serial_selection_replaces_session(
    current_id: Option<&str>,
    selected_id: &str,
    saving_current_draft: bool,
) -> bool {
    current_id != Some(selected_id) && !(current_id.is_none() && saving_current_draft)
}

fn trim_logs(logs: &mut VecDeque<(String, Vec<u8>)>) {
    while logs.len() > 256 || logs.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() > 1024 * 1024
    {
        logs.pop_front();
    }
}
