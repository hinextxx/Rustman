use super::*;
use gpui_kit::component::{
    Disableable,
    input::{Input, InputEvent, Textarea, TextareaState},
    select::{Select, SelectEvent},
};
use rustman_application::{
    domain::request::BinaryAttachment,
    payloads::{self, PayloadEncoding},
    simulator::SimulatorId,
    simulators::{LocalSimulators, live_events as policy},
};
mod payload_file;
mod recipients;
mod attachments;
mod presets;
mod sequence;

pub(in crate::gui::views::app_view) struct EventComposer {
    owner: WeakEntity<RustmanAppView>,
    kind: SimulatorKind,
    id: SimulatorId,
    controller: LocalSimulators,
    message: Entity<TextareaState>,
    name: Entity<InputState>,
    event_id: Entity<InputState>,
    frame_select: Entity<SelectState<SearchableVec<&'static str>>>,
    encoding_select: Entity<SelectState<SearchableVec<&'static str>>>,
    frame: &'static str,
    encoding: PayloadEncoding,
    generation: u64,
    loading: bool,
    retired: bool,
    workspace: Option<(rustman_application::domain::WorkspaceId, std::path::PathBuf)>,
    pending: bool,
    status: String,
    attachments: Vec<BinaryAttachment>,
    namespace: String,
    recipient_scope: &'static str,
    recipient_scope_select: Entity<SelectState<SearchableVec<&'static str>>>,
    selected_peers: std::collections::BTreeSet<String>,
    peer_ids: Vec<String>,
    peer_total: usize,
    peers_pending: bool,
    presets: presets::PresetState,
    sequence: sequence::SequenceState,
}
impl EventComposer {
    fn valid(&self, cx: &App) -> bool {
        !self.retired && super::ownership::current_instance(&self.owner, self.kind, &self.id, cx)
            && self.owner.upgrade().is_some_and(|owner| owner.read(cx).workspaces.identity() == self.workspace)
    }

    fn change_format(&mut self, frame: &'static str, encoding: PayloadEncoding, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.valid(cx) { return; }
        self.generation = self.generation.wrapping_add(1);
        let original = self.message.read(cx).value().to_string();
        let converted = if original.is_empty() { Ok(String::new()) } else {
            policy::websocket(self.frame, self.encoding, &original)
                .and_then(|_| payloads::prepare(self.encoding, &original))
                .and_then(|bytes| payloads::file_input(encoding, bytes))
        };
        match converted {
            Ok(input) => {
                self.frame = frame;
                self.encoding = encoding;
                self.message.update(cx, |state, cx| state.set_value(input, window, cx));
                self.status = "Format changed; nothing sent.".into();
            }
            Err(error) => self.status = format!("Conversion rejected: {error}"),
        }
        self.frame_select.update(cx, |state, cx| state.set_selected_value(&self.frame, window, cx));
        self.encoding_select.update(cx, |state, cx| {
            let options = if self.frame == "Binary" { vec!["Hex"] } else { vec!["Text", "JSON"] };
            state.set_items(SearchableVec::new(options), window, cx);
            state.set_selected_value(&self.encoding.label(), window, cx);
        });
        cx.notify();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.pending || self.loading || self.peers_pending || !self.valid(cx) {
            return;
        }
        let event = match self.current_event(cx) {
            Ok(event) => event,
            Err(error) => { self.status = error; cx.notify(); return; }
        };
        let target = match self.selected_target() {
            Ok(target) => target,
            Err(error) => { self.status=error; cx.notify(); return; }
        };
        self.pending = true;
        self.generation = self.generation.wrapping_add(1);
        self.status = "Queuing this event once...".into();
        cx.notify();
        let controller = self.controller.clone();
        let id = self.id.clone();
        let job = tokio::spawn(async move { controller.send_live_event_to(id, event, target).await });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                this.status = if !this.valid(cx) { "Instance retired; no event is retried against its replacement.".into() }
                else { match result {
                    Ok(Ok(receivers)) => format!("Queued for {receivers} current stream receivers. This is not peer delivery confirmation."),
                    Ok(Err(error)) => error.to_string(),
                    Err(_) => "Event task interrupted; outcome unknown. No automatic retry.".into(),
                } };
                cx.notify();
            });
        }).detach();
    }
}
impl Render for EventComposer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.pending || !self.valid(cx);
        let controls = v_flex().w_full().flex_shrink_0().gap_2()
            .child(Label::new(match self.kind {
                SimulatorKind::WebSocket => "Send to /ws/live peers. Payload <=16 KiB; no replay or retry.",
                SimulatorKind::Sse => "Send to /sse/live peers. Text <=16 KiB; event ID does not enable replay.",
                _ => "Send to the configured Socket.IO namespace. JSON <=16 KiB; no delivery acknowledgement.",
            }).text_sm().whitespace_normal())
            .child(self.render_recipients(cx))
            .child(self.render_presets(cx))
            .child(self.render_sequence(cx))
            .when(self.kind == SimulatorKind::WebSocket, |v| v.child(h_flex().flex_wrap().gap_2().items_center().flex_shrink_0()
                .child(div().w(px(120.)).h(px(32.)).flex_shrink_0().child(Select::new(&self.frame_select).disabled(disabled)))
                .child(div().w(px(110.)).h(px(32.)).flex_shrink_0().child(Select::new(&self.encoding_select).disabled(disabled)))
                .child(Label::new(payloads::authoring_status(self.encoding, &self.message.read(cx).value(),
                    rustman_application::simulator::MAX_LIVE_MESSAGE_BYTES)).text_sm())
                .child(Button::new("service-load-payload").label(tr("Load file")).outline().loading(self.loading)
                    .disabled(disabled || self.loading).on_click(cx.listener(|this, _, window, cx| this.load_payload(window, cx))))))
            .when(self.kind != SimulatorKind::WebSocket, |v| v.child(h_flex().h(px(32.)).flex_shrink_0().gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&self.name).disabled(disabled)))
                .when(self.kind == SimulatorKind::Sse, |v| v.child(div().flex_1().min_w_0().child(Input::new(&self.event_id).disabled(disabled))))))
            .when(self.kind == SimulatorKind::SocketIo, |v| v
                .child(Label::new(format!("Namespace: {} | JSON argument 1, binary array argument 2", self.namespace)).text_sm().whitespace_normal())
                .child(h_flex().flex_wrap().gap_1().flex_shrink_0()
                    .child(Button::new("service-attach-file").small().outline().icon(IconName::Plus).label(tr("Attach files"))
                        .loading(self.loading).disabled(disabled || self.loading || self.attachments.len() >= 8)
                        .tooltip(tr("Up to 8 files, 256 KiB total. Loading never emits an event."))
                        .on_click(cx.listener(|this, _, window, cx| this.load_attachments(window, cx))))
                    .child(Label::new(format!("{} file(s), {} B", self.attachments.len(),
                        self.attachments.iter().map(|a| a.bytes.len()).sum::<usize>())).text_sm())
                    .children(self.attachments.iter().enumerate().map(|(index, attachment)| {
                        let name: String = attachment.name.chars().take(20).collect();
                        Button::new(("service-attachment", index)).small().outline().icon(IconName::Close)
                            .label(format!("{name} - {} B", attachment.bytes.len())).tooltip(format!("Remove {}", attachment.name))
                            .disabled(disabled).on_click(cx.listener(move |this, _, _, cx| {
                                if !this.pending && this.valid(cx) && index < this.attachments.len() {
                                    this.attachments.remove(index);
                                    this.generation = this.generation.wrapping_add(1);
                                    this.status = "Attachment removed; nothing sent.".into(); cx.notify();
                                }
                            }))
                    })))
                .child(Label::new(payloads::authoring_status(PayloadEncoding::Json, &self.message.read(cx).value(),
                    rustman_application::simulator::MAX_LIVE_MESSAGE_BYTES)).text_sm()))
            ;
        v_flex().size_full().min_h_0().gap_2()
            .child(div().h(px(160.)).flex_shrink_0().child(
                ui_layout::fill_scroll_viewport("service-event-controls", controls),
            ))
            .child(div().flex_1().min_h_0().child(Textarea::new(&self.message).h_full().disabled(disabled)))
            .child(self.render_preset_notice())
            .child(div().id("service-event-feedback").w_full().h_auto().max_h(px(48.)).flex_shrink_0().overflow_y_scrollbar()
                .child(Label::new(if self.valid(cx) { self.status.clone() } else { "Service stopped or replaced; reopen from the active instance.".into() }).text_sm().whitespace_normal()))
            .child(Button::new("service-send-event").label(tr("Send once")).primary().flex_shrink_0().loading(self.pending && self.sequence.cancellation.is_none()).disabled(disabled || self.loading || self.peers_pending)
                .on_click(cx.listener(|this, _, _, cx| this.send(cx))))
            .child(self.sequence_actions(cx))
    }
}
impl RustmanAppView {
    pub(super) fn open_service_event_composer(
        &mut self,
        kind: SimulatorKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self
            .local_services
            .instances
            .get(&kind)
            .filter(|v| v.state == SimulatorState::Ready)
        else {
            return;
        };
        let owner = cx.entity();
        let view = cx.new(|cx| {
            cx.observe(&owner, |this: &mut EventComposer, _, cx| {
                if !this.valid(cx) { this.retired = true; this.generation = this.generation.wrapping_add(1); this.sequence.stop(); }
                cx.notify();
            }).detach();
            let view = EventComposer {
                owner: owner.downgrade(),
                kind,
                id: instance.id.clone(),
                controller: self.local_services.controller.clone(),
                message: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .rows(8)
                        .localized_placeholder("Message sent only when Send once is clicked", window, cx)
                }),
                name: cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value("message")
                        .localized_placeholder("SSE / Socket.IO event name", window, cx)
                }),
                event_id: cx.new(|cx| {
                    InputState::new(window, cx).localized_placeholder("Optional SSE event ID (no replay)", window, cx)
                }),
                frame_select: cx.new(|cx| SelectState::new(SearchableVec::new(vec!["Text", "Binary"]), Some(IndexPath::default()), window, cx)),
                encoding_select: cx.new(|cx| SelectState::new(SearchableVec::new(vec!["Text", "JSON"]), Some(IndexPath::default()), window, cx)),
                recipient_scope: "All current peers",
                recipient_scope_select: cx.new(|cx| SelectState::new(SearchableVec::new(vec!["All current peers", "Selected peers"]), Some(IndexPath::default()), window, cx)),
                selected_peers: Default::default(),
                peer_ids: Vec::new(),
                peer_total: 0,
                peers_pending: false,
                presets: presets::PresetState::new(window, cx),
                sequence: sequence::SequenceState::new(window, cx),
                frame: "Text",
                encoding: PayloadEncoding::Text,
                generation: 0,
                loading: false,
                retired: false,
                workspace: self.workspaces.identity(),
                pending: false,
                status: "No event sent.".into(),
                attachments: Vec::new(),
                namespace: match &instance.profile.config {
                    SimulatorConfig::SocketIo(config) => config.namespace.clone(),
                    _ => String::new(),
                },
            };
            cx.subscribe_in(&view.recipient_scope_select, window, |this, _, event: &SelectEvent<SearchableVec<&'static str>>, _, cx| {
                if let SelectEvent::Confirm(Some(scope))=event {
                    this.recipient_scope = *scope;
                    this.status="Recipient scope changed; nothing sent.".into();
                    cx.notify();
                }
            }).detach();
            cx.subscribe(&view.message, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { this.generation = this.generation.wrapping_add(1); cx.notify(); }
            }).detach();
            for input in [&view.name, &view.event_id] {
                cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) { this.generation = this.generation.wrapping_add(1); cx.notify(); }
                }).detach();
            }
            cx.subscribe_in(&view.frame_select, window, |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                let SelectEvent::Confirm(Some(frame)) = event else { return; };
                this.change_format(frame, if *frame == "Binary" { PayloadEncoding::Hex } else { PayloadEncoding::Text }, window, cx);
            }).detach();
            cx.subscribe_in(&view.encoding_select, window, |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                let SelectEvent::Confirm(Some(label)) = event else { return; };
                if let Some(encoding) = PayloadEncoding::from_label(label) { this.change_format(this.frame, encoding, window, cx); }
            }).detach();
            view
        });
        self.service_event_composer = Some(view.downgrade());
        let refresh = view.clone();
        command_admission::defer_window_operation(self.window_handle, cx, move |_,cx| {
            refresh.update(cx, |view,cx| {
                view.refresh_peers(cx);
                view.preset_command(None, cx);
            });
        });
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(720.));
            layout
                .frame(dialog)
                .title(tr("Send service event"))
                .child(layout.pane(px(480.)).child(view.clone()))
        });
    }
}
