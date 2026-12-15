//! Independent Core NATS editor. Live handles never enter the saved definition.
use super::*;
use gpui_kit::component::{
    Disableable,
    checkbox::Checkbox,
    input::{Editor, EditorState, Input},
    select::{Select, SelectEvent},
    text::TextView,
};
use rustman_application::{
    domain::request::{
        InputRow, NatsDefinition, NatsSubscriptionDefinition, PayloadEncoding, ProtocolDefinition,
        RequestDefinition,
    },
    nats::{self as policy, NatsClient, NatsService, NatsTranscript, SendKind},
    protocol::nats::{NatsCommand, NatsMessage, NatsOutcome, NatsState},
};
use tokio_util::sync::CancellationToken;

mod jetstream;
mod persistence;
mod security;

struct HeaderRow {
    key: Entity<InputState>,
    value: Entity<InputState>,
    enabled: bool,
}
struct SubscriptionRow {
    id: String,
    subject: Entity<InputState>,
    queue: Entity<InputState>,
}

pub(super) struct NatsWorkspace {
    service: NatsService,
    runtime: tokio::runtime::Handle,
    tx: GuiIntentSender,
    id: Option<String>,
    preferred: Option<String>,
    observed_selection: Option<String>,
    baseline: Option<(String, NatsDefinition)>,
    pending: Option<(String, NatsDefinition)>,
    creating: bool,
    saving: bool,
    save_pending: Option<(uuid::Uuid, String, NatsDefinition)>,
    draft_pending: Option<(uuid::Uuid, bool, String, NatsDefinition)>,
    name: Entity<InputState>,
    pub(super) url: Entity<InputState>,
    timeout: Entity<InputState>,
    subject: Entity<InputState>,
    reply: Entity<InputState>,
    payload: Entity<EditorState>,
    encoding: Entity<SelectState<SearchableVec<&'static str>>>,
    encoding_mode: PayloadEncoding,
    headers: Vec<HeaderRow>,
    subscriptions: Vec<SubscriptionRow>,
    context: crate::gui::environment::TemplateContext,
    security: Option<rustman_application::domain::request::NatsSecuritySelection>,
    jetstream: jetstream::JetStreamPanel,
    tls_profiles: Vec<rustman_application::domain::tls::TlsProfile>,
    client: Option<NatsClient>,
    cancellation: Option<CancellationToken>,
    command_pending: bool,
    closing: bool,
    generation: uuid::Uuid,
    job: Option<Task<()>>,
    command_job: Option<Task<()>>,
    status: String,
    tab: usize,
    transcript: NatsTranscript,
    inspected: usize,
    revision: u64,
}

pub(super) struct PayloadExport(pub Vec<u8>);
impl EventEmitter<PayloadExport> for NatsWorkspace {}

impl Drop for NatsWorkspace {
    fn drop(&mut self) {
        if let Some(token) = &self.cancellation {
            token.cancel();
        }
    }
}

impl NatsWorkspace {
    pub(super) fn new(
        service: NatsService,
        tx: GuiIntentSender,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = Self {
            service,
            runtime: tokio::runtime::Handle::current(),
            tx,
            id: None,
            preferred: None,
            observed_selection: None,
            baseline: None,
            pending: None,
            creating: false,
            saving: false,
            save_pending: None,
            draft_pending: None,
            name: Self::input("Untitled NATS Request", "Request name", window, cx),
            url: Self::input("", "nats://127.0.0.1:4222", window, cx),
            timeout: Self::input("2000", "Timeout ms", window, cx),
            subject: Self::input("", "Publish or request subject", window, cx),
            reply: Self::input("", "Reply subject (Publish only)", window, cx),
            payload: cx
                .new(|cx| EditorState::new(window, cx).localized_placeholder("Payload - up to 64 KiB", window, cx)),
            encoding: cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(vec!["Text", "JSON", "Hex"]),
                    Some(IndexPath::default()),
                    window,
                    cx,
                )
            }),
            encoding_mode: PayloadEncoding::Text,
            headers: Vec::new(),
            subscriptions: Vec::new(),
            context: crate::gui::environment::capture_environment([]),
            security: None,
            jetstream: jetstream::JetStreamPanel::new(window, cx),
            tls_profiles: Vec::new(),
            client: None,
            cancellation: None,
            command_pending: false,
            closing: false,
            generation: uuid::Uuid::new_v4(),
            job: None,
            command_job: None,
            status: "Disconnected - no automatic connect, resubscribe or replay".into(),
            tab: 0,
            transcript: NatsTranscript::default(),
            inspected: 0,
            revision: 0,
        };
        cx.observe(&view.payload, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &view.encoding,
            window,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                let SelectEvent::Confirm(value) = event;
                let Some(next) = value.and_then(PayloadEncoding::from_label) else {
                    return;
                };
                let raw = this.payload.read(cx).value().to_string();
                let converted = if raw.is_empty() {
                    Ok(String::new())
                } else {
                    rustman_application::payloads::prepare(this.encoding_mode, &raw)
                        .and_then(|bytes| rustman_application::payloads::file_input(next, bytes))
                };
                match converted {
                    Ok(value) => {
                        this.encoding_mode = next;
                        this.payload
                            .update(cx, |state, cx| state.set_value(value, window, cx));
                    }
                    Err(error) => {
                        this.status = error;
                        this.encoding.update(cx, |state, cx| {
                            state.set_selected_value(&this.encoding_mode.label(), window, cx)
                        });
                    }
                }
                cx.notify();
            },
        )
        .detach();
        view
    }

    fn input(
        value: &str,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(value.to_string())
                .placeholder(placeholder)
        });
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        state
    }

    pub(super) fn set_context(
        &mut self,
        context: crate::gui::environment::TemplateContext,
        profiles: Vec<rustman_application::domain::tls::TlsProfile>,
    ) {
        self.context = context;
        self.tls_profiles = profiles;
    }
    pub(super) fn shutdown_service(&mut self, cx: &mut Context<Self>) -> NatsService {
        self.disconnect(cx);
        self.service.clone()
    }
    fn connected(&self) -> bool {
        self.client
            .as_ref()
            .is_some_and(|client| *client.state().borrow() == NatsState::Connected)
    }

    pub(super) fn connect(&mut self, cx: &mut Context<Self>) {
        if self.cancellation.is_some() {
            self.disconnect(cx);
            return;
        }
        if self.saving || self.creating {
            return;
        }
        let draft = match self.capture(cx) {
            Ok(draft) => draft,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let generation = uuid::Uuid::new_v4();
        self.generation = generation;
        let cancellation = CancellationToken::new();
        self.cancellation = Some(cancellation.clone());
        self.status = "Connecting to selected NATS peer...".into();
        self.transcript.clear();
        self.jetstream.clear_receipts();
        self.inspected = 0;
        let service = self.service.clone();
        let runtime = self.runtime.clone();
        let pending = cancellation.clone();
        let context = self.context.clone();
        let options = rustman_application::preparation::PreparationOptions {
            tls_profiles: self.tls_profiles.clone(),
            ..Default::default()
        };
        let connect = runtime.spawn(async move {
            service
                .connect_definition(&draft, &context, &options, pending)
                .await
        });
        self.job = Some(cx.spawn(async move |this, cx| {
            let (client, mut inbox) = match connect.await {
                Ok(Ok(connection)) => connection,
                result => {
                    let message = match result { Ok(Err(error)) => error.to_string(), _ => "NATS connection task failed".into() };
                    let _ = this.update(cx, |view, cx| { if view.generation == generation { view.cancellation = None; view.closing = false; view.status = message; cx.notify(); } });
                    return;
                }
            };
            let mut state = client.state();
            if this.update(cx, |view, cx| {
                if view.generation == generation { view.client = Some(client.clone()); view.status = "Connected - subscribe explicitly; Publish means flushed, not durable".into(); cx.notify(); }
            }).is_err() { cancellation.cancel(); }
            let reason = loop {
                if let NatsState::Closed(error) = state.borrow().clone() {
                    break error.map(|e| e.to_string()).unwrap_or_else(|| "Disconnected".into());
                }
                tokio::select! {
                    biased;
                    _ = cancellation.cancelled() => break "Disconnected - no automatic replay".into(),
                    changed = state.changed() => if changed.is_err() { break "NATS state channel closed".into(); },
                    message = inbox.recv() => match message {
                        Some(message) => {
                            let accepted = client.accepts(&message);
                            if this.update(cx, |view, cx| {
                                if view.generation == generation && accepted && view.client.as_ref().is_some_and(|client| client.accepts(&message)) {
                                    if let Err(error) = view.transcript.push(message) { view.status = error.to_string(); cancellation.cancel(); }
                                    view.inspected = view.transcript.messages().len().saturating_sub(1);
                                    view.revision = view.revision.wrapping_add(1); cx.notify();
                                }
                            }).is_err() { break "NATS editor closed".into(); }
                        }
                        None => {
                            tokio::select! {
                                _ = cancellation.cancelled() => break "Disconnected".into(),
                                _ = state.changed() => {},
                            }
                        }
                    }
                }
            };
            let cleanup = runtime.spawn(async move { client.close().await }).await;
            let _ = this.update(cx, |view, cx| {
                if view.generation != generation { return; }
                view.client = None; view.cancellation = None; view.closing = false; view.command_pending = false;
                view.jetstream.disconnect_receipts();
                view.status = if !matches!(cleanup, Ok(Ok(()))) { "NATS cleanup was not acknowledged; retry Quit".into() }
                    else if view.credential_missing() { "Session credentials unavailable - disconnected; re-enter explicitly".into() }
                    else { reason };
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn disconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = &self.cancellation {
            token.cancel();
            self.closing = true;
            self.status = "Disconnecting; waiting for cleanup...".into();
        }
        cx.notify();
    }

    pub(super) fn send(&mut self, kind: SendKind, cx: &mut Context<Self>) {
        if self.tab == 3 && matches!(kind, SendKind::Publish) {
            self.jetstream_operation(true, cx);
            return;
        }
        let command = self
            .capture(cx)
            .and_then(|draft| policy::prepare_send(&draft, kind, &self.context));
        match command {
            Ok(command) => self.execute(command, cx),
            Err(error) => {
                self.status = error;
                cx.notify();
            }
        }
    }

    fn execute(&mut self, command: NatsCommand, cx: &mut Context<Self>) {
        if self.command_pending || self.closing {
            return;
        }
        let Some(client) = self.client.clone().filter(|_| self.connected()) else {
            self.status = "Connect to a NATS peer first".into();
            cx.notify();
            return;
        };
        let token = self
            .cancellation
            .as_ref()
            .expect("connected lease")
            .child_token();
        let generation = self.generation;
        self.command_pending = true;
        self.status = "NATS operation pending...".into();
        let ack_attempt = match &command {
            NatsCommand::JetStreamAck { delivery } => Some(delivery.clone()),
            _ => None,
        };
        let work = self
            .runtime
            .spawn(async move { client.execute(command, token).await });
        self.command_job = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |view, cx| {
                if view.generation != generation || view.closing || view.client.is_none() {
                    return;
                }
                view.command_pending = false;
                if let Some(handle) = ack_attempt.as_ref() {
                    if matches!(
                        &outcome,
                        Ok(Err(
                            rustman_application::protocol::nats::NatsError::Invalid(_)
                        ))
                    ) {
                        view.jetstream.unavailable(handle);
                    }
                }
                view.status = match outcome {
                    Ok(Ok(NatsOutcome::Published)) => {
                        "Published and flushed - not a durable or subscriber acknowledgement".into()
                    }
                    Ok(Ok(NatsOutcome::Subscribed(_))) => "Subscribed".into(),
                    Ok(Ok(NatsOutcome::Unsubscribed)) => {
                        "Unsubscribed - queued old-generation messages are ignored".into()
                    }
                    Ok(Ok(NatsOutcome::Reply(message))) => {
                        let result = view.transcript.push(message);
                        view.inspected = view.transcript.messages().len().saturating_sub(1);
                        view.revision = view.revision.wrapping_add(1);
                        result
                            .map(|_| "Reply received".into())
                            .unwrap_or_else(|e| e.to_string())
                    }
                    Ok(Ok(NatsOutcome::JetStreamPublished(ack))) => format!(
                        "JetStream acknowledged {} sequence {}{}",
                        ack.stream,
                        ack.sequence,
                        if ack.duplicate { " (duplicate ID)" } else { "" }
                    ),
                    Ok(Ok(NatsOutcome::JetStreamFetched(rows))) => {
                        let count = rows.len();
                        view.jetstream.receive(rows);
                        format!("Fetched {count} deliveries; no automatic ACK")
                    }
                    Ok(Ok(NatsOutcome::JetStreamAcknowledged(handle))) => {
                        view.jetstream.confirm(&handle);
                        "JetStream ACK confirmed".into()
                    }
                    Ok(Err(error)) => error.to_string(),
                    Err(_) => "NATS operation task failed; disconnect before retrying".into(),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_subscription(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.subscriptions.get(index) else {
            return;
        };
        let handle = self.client.as_ref().and_then(|client| {
            client
                .subscriptions()
                .into_iter()
                .find(|handle| handle.id == row.id)
        });
        let command = if let Some(subscription) = handle {
            Ok(NatsCommand::Unsubscribe { subscription })
        } else {
            policy::prepare_subscription(
                row.id.clone(),
                &NatsSubscriptionDefinition {
                    subject: row.subject.read(cx).value().to_string(),
                    queue_group: row.queue.read(cx).value().to_string(),
                },
                &self.context,
            )
        };
        match command {
            Ok(command) => self.execute(command, cx),
            Err(error) => {
                self.status = error;
                cx.notify();
            }
        }
    }

    fn hydrate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, draft)) = self.pending.take() else {
            return;
        };
        self.security = draft.security;
        self.jetstream.hydrate(draft.jetstream, window, cx);
        for (state, value) in [
            (&self.name, name),
            (&self.url, draft.endpoint),
            (&self.timeout, draft.timeout_ms.to_string()),
            (&self.subject, draft.subject),
            (&self.reply, draft.reply),
        ] {
            state.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.payload
            .update(cx, |state, cx| state.set_value(draft.payload, window, cx));
        self.encoding_mode = draft.payload_encoding;
        self.encoding.update(cx, |state, cx| {
            state.set_selected_value(&self.encoding_mode.label(), window, cx)
        });
        self.headers = draft
            .headers
            .into_iter()
            .map(|row| HeaderRow {
                key: Self::input(&row.key, "Name", window, cx),
                value: Self::input(&row.value, "Value", window, cx),
                enabled: row.enabled,
            })
            .collect();
        self.subscriptions = draft
            .subscriptions
            .into_iter()
            .map(|row| SubscriptionRow {
                id: uuid::Uuid::new_v4().to_string(),
                subject: Self::input(&row.subject, "Subject (* and > allowed)", window, cx),
                queue: Self::input(&row.queue_group, "Optional queue group", window, cx),
            })
            .collect();
    }
}

impl Render for NatsWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.hydrate(window, cx);
        let live = self.cancellation.is_some();
        let editing = self.saving || self.creating;
        let command_disabled = !self.connected() || self.command_pending || self.closing || editing;
        v_flex().size_full().min_w_0().min_h_0().gap(WORKSPACE_GAP)
            .child(h_flex().gap(WORKSPACE_GAP).items_center().flex_shrink_0().flex_wrap()
                .child(div().flex_1().min_w(px(220.)).child(Input::new(&self.url).disabled(live || editing).cleanable(true)))
                .child(tr("Timeout ms"))
                .child(div().w(px(88.)).child(Input::new(&self.timeout).disabled(live || editing)))
                .child(form_action("nats-security").label(tr("Security")).disabled(live || editing).on_click(cx.listener(|this, _, window, cx| this.open_security(window, cx))))
                .when(self.security.as_ref().and_then(|security| security.authentication.as_ref()).is_some(), |row| row.child(form_action("nats-forget").label(tr("Forget")).disabled(self.credential_missing()).tooltip("Forget this session credential and disconnect; saved references remain").on_click(cx.listener(|this, _, _, cx| this.forget_credential(cx)))))
                .child(form_action("nats-save").label(tr("Save")).disabled(editing).on_click(cx.listener(|this, _, _, cx| this.save(cx))))
                .child(form_action("nats-connect").primary().label(if live { tr("Disconnect") } else { tr("Connect") }).disabled(self.closing || editing).on_click(cx.listener(|this, _, _, cx| this.connect(cx)))))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).flex_shrink_0().child(self.security_summary()))
            .child(v_flex().flex_1().flex_basis(px(0.)).min_h_0().min_w_0().overflow_hidden()
                .child(ui_layout::workspace_tabs("nats-editor-tabs").selected_index(self.tab)
                    .child(Tab::new().label(tr("Message"))).child(Tab::new().label(tr("Subscriptions"))).child(Tab::new().label(tr("Headers"))).child(Tab::new().label("JetStream"))
                    .on_click(cx.listener(|this, index: &usize, _, cx| { this.tab = *index; cx.notify(); })))
                .child(match self.tab {
                    1 => self.render_subscriptions(command_disabled, editing, cx).into_any_element(),
                    2 => self.render_headers(editing, cx).into_any_element(),
                    3 => self.render_jetstream_editor(command_disabled, editing, cx).into_any_element(),
                    _ => v_flex().flex_1().min_h_0().min_w_0().gap(WORKSPACE_GAP)
                        .child(h_flex().gap(WORKSPACE_GAP).flex_wrap().items_center().flex_shrink_0()
                            .child(div().flex_1().min_w(px(160.)).child(Input::new(&self.subject).disabled(editing)))
                            .child(div().flex_1().min_w(px(160.)).child(Input::new(&self.reply).disabled(editing)))
                            .child(ui_layout::fixed_form_control(px(88.)).child(Select::new(&self.encoding).with_size(FORM_CONTROL_SIZE).w_full().disabled(editing)))
                            .child(form_action("nats-publish").label(tr("Publish")).disabled(command_disabled).on_click(cx.listener(|this, _, _, cx| this.send(SendKind::Publish, cx))))
                            .child(form_action("nats-request").label(tr("Request")).disabled(command_disabled).on_click(cx.listener(|this, _, _, cx| this.send(SendKind::Request, cx)))))
                        .child(div().flex_1().min_h_0().overflow_hidden().child(Editor::new(&self.payload).size_full().disabled(editing))).into_any_element(),
                }))
            .child(ui_layout::status_strip(cx).child(self.status.clone()))
            .child(if self.tab == 3 { self.render_jetstream_receipts(command_disabled, cx).into_any_element() } else { self.render_messages(cx).into_any_element() })
    }
}

impl NatsWorkspace {
    fn render_subscriptions(
        &self,
        disabled: bool,
        editing: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let editing = editing || self.command_pending;
        let handles = self
            .client
            .as_ref()
            .map(NatsClient::subscriptions)
            .unwrap_or_default();
        v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                Button::new("nats-add-subscription")
                    .small()
                    .label(tr("Add subscription"))
                    .disabled(editing || self.subscriptions.len() >= 8)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.subscriptions.push(SubscriptionRow {
                            id: uuid::Uuid::new_v4().to_string(),
                            subject: Self::input("", "Subject (* and > allowed)", window, cx),
                            queue: Self::input("", "Optional queue group", window, cx),
                        });
                        cx.notify();
                    })),
            )
            .children(self.subscriptions.iter().enumerate().map(|(index, row)| {
                let active = handles.iter().any(|handle| handle.id == row.id);
                h_flex()
                    .gap(WORKSPACE_GAP)
                    .items_center()
                    .p_1()
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&row.subject).disabled(active || editing)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&row.queue).disabled(active || editing)),
                    )
                    .child(
                        form_action(("nats-subscribe", index))
                            .label(if active { tr("Unsubscribe") } else { tr("Subscribe") })
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_subscription(index, cx)
                            })),
                    )
                    .child(
                        Button::new(("nats-remove-subscription", index))
                            .ghost()
                            .icon(IconName::Delete)
                            .disabled(active || editing)
                            .tooltip(tr("Remove this saved subscription definition"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.subscriptions.remove(index);
                                cx.notify();
                            })),
                    )
            }))
    }

    fn render_headers(&self, editing: bool, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                Button::new("nats-add-header")
                    .small()
                    .label(tr("Add header"))
                    .disabled(editing || self.headers.len() >= 32)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.headers.push(HeaderRow {
                            key: Self::input("", "Name", window, cx),
                            value: Self::input("", "Value", window, cx),
                            enabled: true,
                        });
                        cx.notify();
                    })),
            )
            .children(self.headers.iter().enumerate().map(|(index, row)| {
                h_flex()
                    .gap(WORKSPACE_GAP)
                    .items_center()
                    .p_1()
                    .flex_shrink_0()
                    .child(
                        Checkbox::new(("nats-header-enabled", index))
                            .checked(row.enabled)
                            .disabled(editing)
                            .on_click(cx.listener(move |this, checked, _, cx| {
                                this.headers[index].enabled = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&row.key).disabled(editing)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&row.value).disabled(editing)),
                    )
                    .child(
                        Button::new(("nats-remove-header", index))
                            .ghost()
                            .icon(IconName::Delete)
                            .disabled(editing)
                            .tooltip(tr("Remove header"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.headers.remove(index);
                                cx.notify();
                            })),
                    )
            }))
    }

    fn render_messages(&self, cx: &Context<Self>) -> impl IntoElement {
        let messages = self.transcript.messages();
        let selected = messages.get(self.inspected);
        v_flex()
            .flex_1()
            .flex_basis(px(0.))
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                h_flex()
                    .items_center()
                    .gap(WORKSPACE_GAP)
                    .flex_shrink_0()
                    .child(div().flex_1().child(format!(
                        "Messages {}/{} - {} evicted",
                        usize::from(selected.is_some()) + self.inspected,
                        messages.len(),
                        self.transcript.evicted()
                    )))
                    .child(
                        Button::new("nats-message-previous")
                            .small()
                            .label(tr("Previous"))
                            .disabled(self.inspected == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inspected = this.inspected.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("nats-message-next")
                            .small()
                            .label(tr("Next"))
                            .disabled(self.inspected + 1 >= messages.len())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inspected += 1;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("nats-export-payload")
                            .small()
                            .label(tr("Export payload"))
                            .disabled(selected.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(message) =
                                    this.transcript.messages().get(this.inspected)
                                {
                                    cx.emit(PayloadExport(message.payload.clone()));
                                }
                            })),
                    )
                    .child(
                        Button::new("nats-clear-messages")
                            .small()
                            .label(tr("Clear"))
                            .disabled(messages.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.transcript.clear();
                                this.inspected = 0;
                                this.revision = this.revision.wrapping_add(1);
                                cx.notify();
                            })),
                    ),
            )
            .child(if let Some(message) = selected {
                let preview = message_preview(message);
                TextView::markdown(
                    format!("nats-message-{}-{}", self.revision, self.inspected),
                    markdown_code_block("text", &preview),
                )
                .scrollable(true)
                .selectable(true)
                .size_full()
                .min_h_0()
                .into_any_element()
            } else {
                centered_content(
                    "nats-no-messages",
                    v_flex()
                        .items_center()
                        .gap(WORKSPACE_GAP)
                        .child(Icon::new(IconName::Inbox).size(px(32.)))
                        .child(tr("No NATS messages"))
                        .child(tr("Subscribe to a subject or send a Request to inspect replies.")),
                )
                .into_any_element()
            })
    }
}

fn message_preview(message: &NatsMessage) -> String {
    use rustman_application::sockets::{SocketEncoding, SocketEncodingExt};
    let headers = message
        .headers
        .iter()
        .map(|(key, value)| format!("{key}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let bytes = &message.payload[..message.payload.len().min(4096)];
    let text = std::str::from_utf8(bytes).unwrap_or("Binary payload - export the exact bytes");
    format!(
        "Subject: {}\nReply: {}\nStatus: {} {}\n{} bytes (preview up to 4096 bytes)\n\nHeaders\n{}\n\nText\n{}\n\nHex\n{}",
        message.subject,
        message.reply.as_deref().unwrap_or("-"),
        message
            .status
            .map(|s| s.to_string())
            .unwrap_or_else(|| "-".into()),
        message.description.as_deref().unwrap_or(""),
        message.payload.len(),
        headers,
        text,
        SocketEncoding::Hex.display(bytes)
    )
}
