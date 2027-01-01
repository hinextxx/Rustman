//! Independent Redis reads and PubSub. The application owns every live capability.
use super::*;
use gpui_kit::component::{
    input::Input,
    select::{Select, SelectEvent},
    Disableable,
};
use rustman_application::{
    domain::request::{ProtocolDefinition, RedisDefinition, RedisOperation, RequestDefinition},
    domain::{request::RedisSecuritySelection, tls::TlsProfile},
    preparation::PreparationOptions,
    protocol::redis::{RedisRead, RedisReply, RedisState, RedisValue},
    redis::{self as policy, ReadObservation, RedisClient, RedisServices},
    sockets::{SocketEncoding, SocketEncodingExt},
};
use tokio_util::sync::CancellationToken;
mod persistence;
mod pubsub;
mod response;
mod security;
mod write;

pub(super) struct RedisWorkspace {
    service: RedisServices,
    runtime: tokio::runtime::Handle,
    tx: GuiIntentSender,
    id: Option<String>,
    preferred: Option<String>,
    observed_selection: Option<String>,
    baseline: Option<(String, RedisDefinition)>,
    write: write::WritePanel,
    pubsub: pubsub::PubSubPanel,
    tab: usize,
    pending: Option<(String, RedisDefinition)>,
    creating: bool,
    saving: bool,
    save_pending: Option<(uuid::Uuid, String, RedisDefinition)>,
    draft_pending: Option<(uuid::Uuid, bool, String, RedisDefinition)>,
    name: Entity<InputState>,
    pub(super) url: Entity<InputState>,
    timeout: Entity<InputState>,
    key: Entity<InputState>,
    pattern: Entity<InputState>,
    count: Entity<InputState>,
    operation: RedisOperation,
    operation_select: Entity<SelectState<SearchableVec<&'static str>>>,
    key_encoding: SocketEncoding,
    key_select: Entity<SelectState<SearchableVec<&'static str>>>,
    pattern_encoding: SocketEncoding,
    pattern_select: Entity<SelectState<SearchableVec<&'static str>>>,
    context: crate::gui::environment::TemplateContext,
    security: Option<RedisSecuritySelection>,
    security_form: Option<WeakEntity<security::SecurityForm>>,
    tls_profiles: Vec<TlsProfile>,
    credential_generation: uuid::Uuid,
    client: Option<RedisClient>,
    cancellation: Option<CancellationToken>,
    closing: bool,
    command_pending: bool,
    generation: uuid::Uuid,
    job: Option<Task<()>>,
    command_job: Option<Task<()>>,
    status: String,
    response: Option<ReadObservation>,
    revision: u64,
}

pub(super) struct ValueExport(pub Vec<u8>);
impl EventEmitter<ValueExport> for RedisWorkspace {}
pub(super) struct WriteReviewRequested;
impl EventEmitter<WriteReviewRequested> for RedisWorkspace {}
impl Drop for RedisWorkspace {
    fn drop(&mut self) {
        if let Some(token) = &self.cancellation {
            token.cancel();
        }
        self.pubsub.stop();
        self.write.stop();
    }
}

impl RedisWorkspace {
    pub(super) fn new(
        service: RedisServices,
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
            write: write::WritePanel::new(window, cx),
            pubsub: pubsub::PubSubPanel::new(window, cx),
            tab: 0,
            pending: None,
            creating: false,
            saving: false,
            save_pending: None,
            draft_pending: None,
            name: Self::input("Untitled Redis Request", "Request name", window, cx),
            url: cx.new(|cx| InputState::new(window, cx)
                .placeholder("redis://127.0.0.1:6379/0")
                .validate(|value, _| value.len() <= 2048
                    && !value.contains(['@', '?', '#', '%'])
                    && !value.chars().any(char::is_control))),
            timeout: Self::input("2000", "Timeout ms", window, cx),
            key: Self::input("", "Key (empty key is valid)", window, cx),
            pattern: Self::input("*", "MATCH pattern", window, cx),
            count: Self::input("32", "COUNT hint", window, cx),
            operation: RedisOperation::Ping,
            operation_select: Self::select(
                RedisOperation::ALL
                    .into_iter()
                    .map(|op| op.label())
                    .collect(),
                window,
                cx,
            ),
            key_encoding: SocketEncoding::Text,
            key_select: Self::select(vec!["Text", "Hex"], window, cx),
            pattern_encoding: SocketEncoding::Text,
            pattern_select: Self::select(vec!["Text", "Hex"], window, cx),
            context: crate::gui::environment::capture_environment([]),
            security: None,
            security_form: None,
            tls_profiles: Vec::new(),
            credential_generation: uuid::Uuid::new_v4(),
            client: None,
            cancellation: None,
            closing: false,
            command_pending: false,
            generation: uuid::Uuid::new_v4(),
            job: None,
            command_job: None,
            status: "Disconnected - reads require explicit Connect and Execute".into(),
            response: None,
            revision: 0,
        };
        cx.observe(&view.url, |_, _, cx| cx.notify()).detach();
        cx.subscribe(
            &view.operation_select,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, cx| {
                let SelectEvent::Confirm(value) = event;
                if let Some(op) = value.and_then(RedisOperation::from_label) {
                    this.operation = op;
                    cx.notify();
                }
            },
        )
        .detach();
        for (selector, pattern) in [(&view.key_select, false), (&view.pattern_select, true)] {
            cx.subscribe_in(
                selector,
                window,
                move |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                    let SelectEvent::Confirm(value) = event;
                    if let Some(value) = value {
                        this.change_encoding(
                            pattern,
                            if *value == "Hex" {
                                SocketEncoding::Hex
                            } else {
                                SocketEncoding::Text
                            },
                            window,
                            cx,
                        );
                    }
                },
            )
            .detach();
        }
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
    fn select(
        values: Vec<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<SearchableVec<&'static str>>> {
        cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(values),
                Some(IndexPath::default()),
                window,
                cx,
            )
        })
    }
    fn change_encoding(
        &mut self,
        pattern: bool,
        next: SocketEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (input, select, mode) = if pattern {
            (
                &self.pattern,
                &self.pattern_select,
                &mut self.pattern_encoding,
            )
        } else {
            (&self.key, &self.key_select, &mut self.key_encoding)
        };
        let result = mode
            .decode(&input.read(cx).value())
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                if next == SocketEncoding::Text {
                    String::from_utf8(bytes)
                        .map_err(|_| "Binary key cannot be represented as UTF-8; keep Hex".into())
                } else {
                    Ok(next.display(&bytes))
                }
            });
        match result {
            Ok(value) => {
                *mode = next;
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
            Err(error) => {
                self.status = error;
                select.update(cx, |state, cx| {
                    state.set_selected_value(
                        &if *mode == SocketEncoding::Hex {
                            "Hex"
                        } else {
                            "Text"
                        },
                        window,
                        cx,
                    )
                });
            }
        }
        cx.notify();
    }
    pub(super) fn shutdown_service(&mut self, cx: &mut Context<Self>) -> RedisServices {
        self.disconnect(cx);
        self.service.clone()
    }
    fn connected(&self) -> bool {
        self.client
            .as_ref()
            .is_some_and(|client| *client.state().borrow() == RedisState::Connected)
    }
    fn prepared(&self, cx: &App) -> Result<RedisRead, String> {
        self.capture(cx)
            .and_then(|draft| policy::prepare_read(&draft, &self.context))
    }

    pub(super) fn connect(&mut self, cx: &mut Context<Self>) {
        if self.tab == 2 {
            self.status = "Writes use a separate one-shot connection; review SET before sending".into();
            cx.notify();
            return;
        }
        if self.tab == 1 {
            self.toggle_subscription(cx);
            return;
        }
        if self.cancellation.is_some() {
            self.disconnect_read(cx);
            return;
        }
        if self.saving || self.creating || self.pending.is_some() {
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
        self.response = None;
        self.status = "Connecting to selected Redis peer...".into();
        let service = self.service.clone();
        let context = self.context.clone();
        let options = self.options();
        let runtime = self.runtime.clone();
        let pending = cancellation.clone();
        let connect = runtime.spawn(async move {
            service.connect_definition(&draft, &context, &options, pending).await
        });
        self.job=Some(cx.spawn(async move |this,cx| {
            let client=match connect.await {
                Ok(Ok(client))=>client,
                result=>{let error=match result {Ok(Err(error))=>tr(&error).to_owned(),_=>"Redis connection task failed".into()};
                    let _=this.update(cx,|view,cx|{if view.generation==generation {view.cancellation=None;view.closing=false;view.status=error;cx.notify();}});return;}
            };
            let mut state=client.state();
            if this.update(cx,|view,cx|{if view.generation==generation && !view.closing {view.client=Some(client.clone());view.status="Connected - read-only; execute deliberately".into();cx.notify();}}).is_err() {cancellation.cancel();}
            let reason=tokio::select! {
                _=cancellation.cancelled()=>"Disconnected - no automatic reconnect".to_string(),
                result=state.wait_for(|s|matches!(s,RedisState::Closed(_)))=>match result {
                    Ok(value)=>match &*value {RedisState::Closed(Some(error))=>error.to_string(),_=>"Disconnected".into()},
                    Err(_)=>"Redis connection state closed".into(),
                },
            };
            let cleanup=runtime.spawn(async move {client.close().await}).await;
            let _=this.update(cx,|view,cx|{if view.generation==generation {
                view.client=None;view.cancellation=None;view.closing=false;view.command_pending=false;
                view.status=if matches!(cleanup,Ok(Ok(()))) {reason}else{"Redis cleanup was not acknowledged; retry Quit".into()};cx.notify();
            }});
        }));
        cx.notify();
    }

    pub(super) fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.pubsub.stop();
        self.write.stop();
        self.disconnect_read(cx);
    }

    fn disconnect_read(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = &self.cancellation {
            token.cancel();
            self.closing = true;
            self.status = "Disconnecting; waiting for cleanup...".into();
        }
        cx.notify();
    }

    pub(super) fn execute(&mut self, next_page: bool, cx: &mut Context<Self>) {
        if self.tab == 2 {
            cx.emit(WriteReviewRequested);
            return;
        }
        if self.tab == 1 && !next_page {
            self.publish(cx);
            return;
        }
        if self.command_pending || self.closing || self.saving || self.creating {
            return;
        }
        let Some(client) = self.client.clone().filter(|_| self.connected()) else {
            self.status = "Connect to Redis first".into();
            cx.notify();
            return;
        };
        let command = match self.prepared(cx) {
            Ok(command) => command,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let next = if next_page {
            match self.response.as_ref().and_then(|r| r.next.clone()) {
                Some(next) => Some(next),
                None => {
                    self.status = "No next SCAN page; execute a new scan".into();
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        self.command_pending = true;
        self.status = "Redis read pending...".into();
        let token = self
            .cancellation
            .as_ref()
            .expect("connected lease")
            .child_token();
        let generation = self.generation;
        let work = self.runtime.spawn(async move {
            match next {
                Some(next) => client.next_page(next, command, token).await,
                None => client.read(command, token).await,
            }
        });
        self.command_job = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                if view.generation != generation || view.closing || view.client.is_none() {
                    return;
                }
                view.command_pending = false;
                match result {
                    Ok(Ok(observation)) => {
                        view.status = match &observation.reply {
                            RedisReply::ServerError { code, .. } => {
                                format!("Server replied {code} - connection remains open")
                            }
                            RedisReply::ScanPage { cursor, keys } => format!(
                                "SCAN: {} keys; cursor {cursor}{}",
                                keys.len(),
                                if *cursor == 0 {
                                    " - complete"
                                } else {
                                    " - Next page is explicit"
                                }
                            ),
                            _ => format!(
                                "Read completed in {:.2} ms",
                                observation.elapsed.as_secs_f64() * 1000.
                            ),
                        };
                        view.response = Some(observation);
                        view.revision = view.revision.wrapping_add(1);
                    }
                    Ok(Err(error)) => {
                        view.status = error.to_string();
                        view.response = None;
                    }
                    Err(_) => {
                        view.status = "Redis read task failed; disconnect before retrying".into();
                        view.response = None;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn hydrate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, draft)) = self.pending.take() else {
            return;
        };
        for (state, value) in [
            (&self.name, name),
            (&self.url, draft.endpoint),
            (&self.timeout, draft.timeout_ms),
            (&self.key, draft.key),
            (&self.pattern, draft.pattern),
            (&self.count, draft.scan_count),
        ] {
            state.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.operation = draft.operation;
        self.security = draft.security;
        self.write.hydrate(draft.write, window, cx);
        self.pubsub.hydrate(draft.pubsub, draft.publication, window, cx);
        self.key_encoding = draft.key_encoding;
        self.pattern_encoding = draft.pattern_encoding;
        self.operation_select.update(cx, |state, cx| {
            state.set_selected_value(&self.operation.label(), window, cx)
        });
        for (state, encoding) in [
            (&self.key_select, self.key_encoding),
            (&self.pattern_select, self.pattern_encoding),
        ] {
            state.update(cx, |state, cx| {
                state.set_selected_value(
                    &if encoding == SocketEncoding::Hex {
                        "Hex"
                    } else {
                        "Text"
                    },
                    window,
                    cx,
                )
            });
        }
    }
}

impl Render for RedisWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.hydrate(window, cx);
        let live = self.cancellation.is_some() || self.pubsub.busy() || self.write.busy();
        let editing = self.saving || self.creating;
        v_flex().size_full().min_w_0().min_h_0().gap(WORKSPACE_GAP)
            .child(h_flex().gap(WORKSPACE_GAP).items_center().flex_shrink_0().flex_wrap()
                .child(div().flex_1().min_w(px(220.)).child(Input::new(&self.url).cleanable(true).disabled(live||editing)))
                .child(tr("Timeout ms")).child(div().w(px(88.)).child(Input::new(&self.timeout).disabled(live||editing)))
                .child(form_action("redis-security").label(tr("Security")).disabled(live || editing).on_click(cx.listener(|this, _, window, cx| this.open_security(window, cx))))
                .when(self.credential_available(), |row| row.child(form_action("redis-forget")
                    .label(tr("Forget")).tooltip(tr("Clear Redis credentials and disconnect"))
                    .on_click(cx.listener(|this, _, _, cx| this.forget_credential(cx)))))
                .child(form_action("redis-save").label(tr("Save")).disabled(editing).on_click(cx.listener(|this,_,_,cx|this.save(cx)))))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).flex_shrink_0()
                .child(self.security_summary(cx))
                .child(tr(" · Experimental. PubSub spans databases. SET requires review.")))
            .child(ui_layout::workspace_tabs("redis-capability-tabs").selected_index(self.tab)
                .child(Tab::new().label(if self.cancellation.is_some() { "Reads (live)" } else { "Reads" }))
                .child(Tab::new().label(if self.pubsub.busy() { "PubSub (live)" } else { "PubSub" }))
                .child(Tab::new().label(if self.write.pending() { "Writes (pending)" } else { "Writes" }))
                .on_click(cx.listener(|this, index: &usize, _, cx| { this.tab = *index; cx.notify(); })))
            .child(ui_layout::status_strip(cx).child(self.status.clone()))
            .child(match self.tab { 1 => self.render_pubsub(cx).into_any_element(), 2 => self.render_write(cx).into_any_element(), _ => self.render_reads(cx).into_any_element() })
    }
}

impl RedisWorkspace {
    fn render_reads(&self, cx: &Context<Self>) -> impl IntoElement {
        let live = self.cancellation.is_some();
        let editing = self.saving || self.creating;
        let disabled = !self.connected() || self.command_pending || self.closing || editing;
        v_flex().flex_1().min_w_0().min_h_0().gap(WORKSPACE_GAP)
            .child(h_flex().gap(WORKSPACE_GAP).items_center().flex_shrink_0().flex_wrap()
                .child(form_action("redis-connect").primary().label(if live {tr("Disconnect")}else{tr("Connect")}).disabled(self.closing||editing).on_click(cx.listener(|this,_,_,cx|this.connect(cx))))
                .child(ui_layout::fixed_form_control(px(110.)).child(Select::new(&self.operation_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(editing||self.command_pending)))
                .when(self.operation==RedisOperation::Scan,|row|row
                    .child(div().flex_1().min_w(px(180.)).child(Input::new(&self.pattern).disabled(editing)))
                    .child(ui_layout::fixed_form_control(px(88.)).child(Select::new(&self.pattern_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(editing)))
                    .child("COUNT").child(div().w(px(72.)).child(Input::new(&self.count).disabled(editing))))
                .when(!matches!(self.operation,RedisOperation::Ping|RedisOperation::Scan),|row|row
                    .child(div().flex_1().min_w(px(180.)).child(Input::new(&self.key).disabled(editing)))
                    .child(ui_layout::fixed_form_control(px(88.)).child(Select::new(&self.key_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(editing))))
                .child(form_action("redis-execute").label(if self.command_pending {"Reading..."}else{tr("Execute")}).disabled(disabled).on_click(cx.listener(|this,_,_,cx|this.execute(false,cx)))))
            .child(self.render_response(cx))
    }
}
