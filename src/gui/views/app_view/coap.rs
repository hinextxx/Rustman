//! CoAP presentation. The application service owns transport admission and execution.
use super::*;
pub(super) mod response;
pub(super) mod payload;
use gpui_kit::component::{
    input::{Editor, EditorState, Input},
    select::{Select, SelectEvent},
    Disableable,
};
use rustman_application::{
    coap::{self as policy, inspection::RetainedResponse, CoapService},
    domain::request::{CoapDefinition, CoapMethod, ProtocolDefinition},
    payloads::{self, PayloadEncoding},
};
use tokio_util::sync::CancellationToken;

pub(super) struct CoapWorkspace {
    service: CoapService,
    tx: GuiIntentSender,
    id: Option<String>,
    observed_selection: Option<String>,
    preferred: Option<String>,
    baseline: Option<(String, CoapDefinition)>,
    creating: bool,
    name: Entity<InputState>,
    pub(super) url: Entity<InputState>,
    payload: Entity<EditorState>,
    encoding: Entity<SelectState<SearchableVec<&'static str>>>,
    encoding_mode: PayloadEncoding,
    timeout: Entity<InputState>,
    content_format: Entity<InputState>,
    accept: Entity<InputState>,
    method: CoapMethod,
    confirmable: bool,
    pending: Option<(String, CoapDefinition)>,
    saving: bool,
    save_pending: Option<(uuid::Uuid, String, CoapDefinition)>,
    cancellation: Option<CancellationToken>,
    job: Option<Task<()>>,
    generation: u64,
    revision: u64,
    payload_file_generation: u64,
    status: String,
    response: Option<RetainedResponse>,
    response_tab: usize,
}

impl Drop for CoapWorkspace {
    fn drop(&mut self) {
        if let Some(token) = &self.cancellation {
            token.cancel();
        }
    }
}

impl CoapWorkspace {
    pub(super) fn new(
        service: CoapService,
        tx: GuiIntentSender,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = Self {
            service,
            tx,
            id: None,
            observed_selection: None,
            preferred: None,
            baseline: None,
            creating: false,
            name: cx.new(|cx| InputState::new(window, cx).default_value("Untitled CoAP Request")),
            url: cx
                .new(|cx| InputState::new(window, cx).placeholder("coap://localhost:5683/hello")),
            payload: cx.new(|cx| EditorState::new(window, cx).localized_placeholder("Payload", window, cx)),
            encoding: cx.new(|cx| SelectState::new(SearchableVec::new(vec!["Text", "JSON", "Hex"]),
                Some(IndexPath::default()), window, cx)),
            encoding_mode: PayloadEncoding::Text,
            timeout: cx.new(|cx| InputState::new(window, cx).default_value("10000")),
            content_format: cx
                .new(|cx| InputState::new(window, cx).localized_placeholder("Optional format ID", window, cx)),
            accept: cx.new(|cx| InputState::new(window, cx).localized_placeholder("Optional format ID", window, cx)),
            method: CoapMethod::Get,
            confirmable: true,
            pending: None,
            saving: false,
            save_pending: None,
            cancellation: None,
            job: None,
            generation: 0,
            revision: 0,
            payload_file_generation: 0,
            status: "Ready - CoAP over UDP; DTLS is not enabled".into(),
            response: None,
            response_tab: 0,
        };
        for input in [&view.name, &view.url, &view.timeout, &view.content_format, &view.accept] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        cx.observe(&view.payload, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&view.payload, |this, _, event, _| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                this.payload_file_generation = this.payload_file_generation.wrapping_add(1);
            }
        }).detach();
        cx.subscribe_in(&view.encoding, window, |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
            let SelectEvent::Confirm(value) = event;
            if let Some(next) = value.and_then(PayloadEncoding::from_label) {
                this.change_encoding(next, window, cx);
            }
        }).detach();
        view
    }

    fn change_encoding(&mut self, next: PayloadEncoding, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.payload.read(cx).value().to_string();
        let converted = if input.is_empty() { Ok(String::new()) } else {
            policy::prepare_payload(self.encoding_mode, &input)
                .and_then(|bytes| payloads::file_input(next, bytes))
        };
        match converted {
            Ok(input) if !self.busy() => {
                self.payload_file_generation = self.payload_file_generation.wrapping_add(1);
                self.encoding_mode = next;
                self.payload.update(cx, |state, cx| state.set_value(input, window, cx));
                self.status = "Payload format changed; bytes and Content format unchanged".into();
            }
            result => {
                self.encoding.update(cx, |state, cx| state.set_selected_value(&self.encoding_mode.label(), window, cx));
                self.status = result.err().unwrap_or_else(|| "Wait for the current CoAP operation before editing".into());
            }
        }
        cx.notify();
    }

    pub(super) fn shutdown_service(&mut self, cx: &mut Context<Self>) -> CoapService {
        self.cancel(cx);
        self.service.clone()
    }

    pub(super) fn sync(&mut self, snapshot: &GuiSnapshot, cx: &mut Context<Self>) -> bool {
        // Only the matching save acknowledgment may finish a pending Save.
        if self.saving { return false; }
        let selection_changed = self.observed_selection != snapshot.sidebar.selected_request_id;
        self.observed_selection = snapshot.sidebar.selected_request_id.clone();
        if snapshot.status.last_error.is_some() {
            self.saving = false;
            self.creating = false;
        }
        let selected = super::realtime::request_tabs::editor_request(
            snapshot, RealtimeMode::Coap, self.id.as_ref().or(self.preferred.as_ref()), selection_changed,
        );
        if self.creating && selected.is_some_and(|r| Some(&r.id) == self.id.as_ref()) { return false; }
        if let Some(request) = selected {
            if let ProtocolDefinition::Coap(input) = &request.definition.protocol {
                if self.id.as_ref() != Some(&request.id) || (selection_changed && snapshot.sidebar.selected_request_id.as_ref() == Some(&request.id)) || self.saving {
                    let replaces_input = self.id.as_ref() != Some(&request.id) || !self.saving;
                    if self.id.as_ref() != Some(&request.id) { self.cancel(cx); }
                    self.id = Some(request.id.clone());
                    self.preferred = self.id.clone();
                    self.baseline = Some((request.name.clone(), input.clone()));
                    if replaces_input { self.pending = self.baseline.clone(); }
                    self.creating = false;
                    self.saving = false;
                    if replaces_input {
                        self.response = None;

                    }
                    self.status = "Ready".into();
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
            self.cancel(cx);
            self.preferred = None;
            self.baseline = None;
            self.pending = Some(("Untitled CoAP Request".into(), CoapDefinition::default()));
            self.response = None;
            self.status = "Request closed".into();
            cx.notify();
        }
        false
    }

    pub(super) fn request_id(&self) -> Option<&String> { self.id.as_ref() }
    pub(super) fn prefer(&mut self, id: Option<String>) { self.preferred = id; }
    pub(super) fn busy(&self) -> bool { self.saving || self.creating || self.cancellation.is_some() }
    pub(super) fn dirty(&self, cx: &App) -> bool {
        if self.pending.is_some() { return false; }
        match (&self.baseline, self.capture(cx)) {
            (Some((name, draft)), Ok(current)) => self.name.read(cx).value().as_ref() != name || current != *draft,
            (None, Ok(current)) => current != CoapDefinition::default() || self.name.read(cx).value().as_ref() != "Untitled CoAP Request",
            (_, Err(_)) => true,
        }
    }
    pub(super) fn rename(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.name.update(cx, |state, cx| state.set_value(name, window, cx));
        self.flush(cx)
    }

    pub(super) fn expect_selection(&mut self) {
        self.observed_selection = None;
    }

    pub(super) fn flush(&self, cx: &Context<Self>) -> Result<(), String> {
        if self.pending.is_some() || self.saving {
            return Ok(());
        }
        if self.id.is_none()
            && self.url.read(cx).value().is_empty()
            && self.payload.read(cx).value().is_empty()
        {
            return Ok(());
        }
        let draft = self.capture(cx)?;
        self.tx
            .send(GuiIntent::SaveCoapRequest {
                request_id: self.id.clone(),
                name: self.name.read(cx).value().to_string(),
                draft: Box::new(draft),
            })
            .map_err(|e| e.message().to_string())
    }

    fn capture(&self, cx: &App) -> Result<CoapDefinition, String> {
        let optional = |input: &Entity<InputState>| {
            let value = input.read(cx).value();
            if value.trim().is_empty() {
                Ok(None)
            } else {
                value.trim().parse::<u16>().map(Some).map_err(|_| {
                    "Content format and Accept require a 16-bit unsigned ID".to_string()
                })
            }
        };
        Ok(CoapDefinition {
            url: self.url.read(cx).value().trim().to_string(),
            method: self.method,
            confirmable: self.confirmable,
            payload: policy::prepare_payload(self.encoding_mode, &self.payload.read(cx).value())?,
            payload_encoding: self.encoding_mode,
            content_format: optional(&self.content_format)?,
            accept: optional(&self.accept)?,
            timeout_ms: self
                .timeout
                .read(cx)
                .value()
                .trim()
                .parse()
                .map_err(|_| "Deadline must be a whole number of milliseconds".to_string())?,
        })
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
            name.clone(), ProtocolDefinition::Coap(draft.clone()),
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
            self.observed_selection = Some(id.clone());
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

    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.cancellation.take() {
            token.cancel();
            self.status = "Cancelled".into();
        }
        self.generation = self.generation.wrapping_add(1);
        self.job.take();
        cx.notify();
    }


    pub(super) fn new_request(&mut self, name: String, cx: &mut Context<Self>) {
        if self.busy() { return; }
        if let Err(error) = self.flush(cx) {
            self.status = error;
            cx.notify();
            return;
        }
        match self.tx.send(GuiIntent::SaveCoapRequest {
            request_id: None,
            name,
            draft: Box::default(),
        }) {
            Ok(()) => {
                self.creating = true;
                self.status = "Creating CoAP draft...".into();
            }
            Err(error) => self.status = error.message().into(),
        }
        cx.notify();
    }

    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        self.execute(false, cx);
    }

    fn execute(&mut self, observing: bool, cx: &mut Context<Self>) {
        if self.cancellation.is_some() {
            self.cancel(cx);
            return;
        }
        let request = match self.capture(cx) {
            Ok(request) => request,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let cancellation = CancellationToken::new();
        self.cancellation = Some(cancellation.clone());
        self.status = "Sending CoAP request...".into();
        self.response = None;

        let service = self.service.clone();
        self.job = Some(cx.spawn(async move |this, cx| {
            let result = if observing {
                let (tx, mut rx) = tokio::sync::mpsc::channel(16);
                let work = service.observe(request, cancellation, tx);
                tokio::pin!(work);
                loop {
                    tokio::select! {
                        result = &mut work => break result.map(|_| None),
                        Some(response) = rx.recv() => {
                            if this.update(cx, |this,cx| {
                                if generation == this.generation { this.show_response(response, true); cx.notify(); }
                            }).is_err() { break Err(rustman_application::protocol::ProtocolError::RuntimeUnavailable); }
                        }
                    }
                }
            } else { service.exchange(request, cancellation).await.map(Some) };
            let _ = this.update(cx, |this,cx| {
                if generation != this.generation { return; }
                this.cancellation = None;
                match result {
                    Ok(Some(response)) => this.show_response(response, false),
                    Ok(None) => this.status = "Observation completed".into(),
                    Err(error) => this.status = error.user_message(),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn show_response(
        &mut self,
        response: rustman_application::protocol::coap::CoapResponse,
        observing: bool,
    ) {
        self.revision = self.revision.wrapping_add(1);
        self.status = format!(
            "{}{} | {} ms | {} bytes",
            if observing { "Observing: " } else { "Status: " },
            response.code,
            response.elapsed_ms,
            response.payload.len()
        );
        let response = RetainedResponse::new(response);
        if self.response_tab == 2 && !response.json {
            self.response_tab = usize::from(response.text.is_none());
        } else if self.response.is_none() && response.text.is_none() {
            self.response_tab = 1;
        }
        self.response = Some(response);
    }
}

impl Render for CoapWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((name, input)) = self.pending.take() {
            self.payload_file_generation = self.payload_file_generation.wrapping_add(1);
            let (encoding, payload) = policy::hydrate_payload(&input.payload, input.payload_encoding);
            self.encoding_mode = encoding;
            self.encoding.update(cx, |state, cx| state.set_selected_value(&encoding.label(), window, cx));
            for (state, value) in [
                (&self.name, name),
                (&self.url, input.url),
                (&self.timeout, input.timeout_ms.to_string()),
                (
                    &self.content_format,
                    input
                        .content_format
                        .map(|n| n.to_string())
                        .unwrap_or_default(),
                ),
                (
                    &self.accept,
                    input.accept.map(|n| n.to_string()).unwrap_or_default(),
                ),
            ] {
                state.update(cx, |state, cx| state.set_value(value, window, cx));
            }
            self.payload.update(cx, |state, cx| {
                state.set_value(
                    payload,
                    window,
                    cx,
                )
            });
            self.method = input.method;
            self.confirmable = input.confirmable;
        }
        let busy = self.cancellation.is_some();
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(px(240.))
                            .min_w(px(240.))
                            .child(Input::new(&self.url).cleanable(true).disabled(busy)),
                    )
                    .child(
                        form_action("coap-save").label(tr("Save")).disabled(busy || self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                    .child(
                        form_action("coap-observe").label(tr("Observe")).disabled(busy || self.method != CoapMethod::Get)
                            .tooltip("GET notifications until the deadline, cancellation or receive budget (256 KiB). Local observed resources are limited to 1 KiB.")
                            .on_click(cx.listener(|this,_,_,cx|this.execute(true,cx))),
                    )
                    .child(
                        form_action("coap-send")
                            .primary()
                            .label(if busy { tr("Cancel") } else { tr("Send") })
                            .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .flex_shrink_0()
                    .children(
                        [
                            (CoapMethod::Get, "GET"),
                            (CoapMethod::Post, "POST"),
                            (CoapMethod::Put, "PUT"),
                            (CoapMethod::Delete, "DELETE"),
                        ]
                        .into_iter()
                        .map(|(method, label)| {
                            Button::new(label)
                                .label(label)
                                .selected(self.method == method)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.method = method;
                                    cx.notify();
                                }))
                        }),
                    )
                    .child(
                        Button::new("coap-confirmable")
                            .label(if self.confirmable {
                                "Confirmable"
                            } else {
                                "Non-confirmable"
                            })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirmable = !this.confirmable;
                                cx.notify();
                            })),
                    )
                    .child(tr("Deadline (ms)"))
                    .child(
                        div()
                            .w(px(100.))
                            .child(Input::new(&self.timeout).disabled(busy)),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(tr("Content format"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.content_format).disabled(busy)),
                    )
                    .child(tr("Accept"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.accept).disabled(busy)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        h_flex().items_center().gap_2().flex_shrink_0().min_w_0()
                            .child(div().flex_shrink_0().child(tr("Payload - up to 64 KiB")))
                            .child(ui_layout::fixed_form_control(px(110.)).child(
                                Select::new(&self.encoding).with_size(FORM_CONTROL_SIZE).w_full().disabled(busy || self.saving)))
                            .child(div().flex_1().min_w_0().text_xs().overflow_hidden()
                                .child(payloads::authoring_status(self.encoding_mode,
                                    &self.payload.read(cx).value(), 64 * 1024)))
                            .child(Button::new("coap-load-payload").small().ghost().icon(IconName::File)
                                .disabled(busy).tooltip(tr("Load exact payload bytes from a file (max 64 KiB)"))
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(payload::LoadPayload)))),
                    )
                    .child(div().flex_1().min_h_0().overflow_hidden()
                        .child(Editor::new(&self.payload).size_full().disabled(busy))),
            )
            .child(self.render_response(cx))
    }
}
