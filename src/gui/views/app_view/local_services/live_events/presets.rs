use super::*;
use rustman_application::{
    simulator::{LiveServiceEvent, WebSocketServicePayload},
    simulators::event_presets::{self, EventPreset, SavedEventPresets},
};

pub(super) struct PresetState {
    operation: uuid::Uuid,
    busy: bool,
    baseline: Option<SavedEventPresets>,
    name: Entity<InputState>,
    selected: Entity<SelectState<SearchableVec<String>>>,
    confirm: Option<(String, &'static str)>,
    notice: String,
}
impl PresetState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EventComposer>) -> Self {
        let selected = cx
            .new(|cx| SelectState::new(SearchableVec::new(Vec::<String>::new()), None, window, cx));
        cx.subscribe(
            &selected,
            |this, _, event: &SelectEvent<SearchableVec<String>>, cx| {
                if matches!(event, SelectEvent::Confirm(_)) {
                    this.presets.confirm = None;
                    this.presets.notice = "Preset selection changed; nothing loaded or sent.".into();
                    cx.notify();
                }
            },
        )
        .detach();
        Self {
            operation: uuid::Uuid::new_v4(),
            busy: false,
            baseline: None,
            name: cx.new(|cx| InputState::new(window, cx).localized_placeholder("New preset name", window, cx)),
            selected,
            confirm: None,
            notice: "Presets not loaded.".into(),
        }
    }
}
impl EventComposer {
    pub(super) fn current_event(&self, cx: &App) -> Result<LiveServiceEvent, String> {
        let message = self.message.read(cx).value().to_string();
        match self.kind {
            SimulatorKind::WebSocket => policy::websocket(self.frame, self.encoding, &message),
            SimulatorKind::Sse => policy::sse(
                message,
                self.name.read(cx).value().to_string(),
                self.event_id.read(cx).value().to_string(),
            ),
            SimulatorKind::SocketIo => policy::socketio(
                message,
                self.name.read(cx).value().to_string(),
                &self.attachments,
            ),
            _ => Err("This service has no manual events".into()),
        }
    }
    pub(super) fn preset_command(
        &mut self,
        replacement: Option<SavedEventPresets>,
        cx: &mut Context<Self>,
    ) {
        if self.presets.busy || self.pending || self.loading || !self.valid(cx) {
            return;
        }
        let Some((workspace, _)) = &self.workspace else {
            return;
        };
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        if owner.read(cx).workspaces.frozen || owner.read(cx).shutdown_pending {
            return;
        }
        let operation = uuid::Uuid::new_v4();
        let saving = replacement.is_some();
        if let Some(input) = &replacement {
            if let Err(error) = event_presets::validate(self.kind, &input.entries) {
                self.presets.notice = error.to_string();
                cx.notify();
                return;
            }
        }
        let accepted = owner.update(cx, |owner, cx| {
            owner.queue_gui_intent(
                GuiIntent::ServiceEventPresets {
                    operation,
                    workspace: *workspace,
                    kind: self.kind,
                    replacement,
                },
                cx,
            )
        });
        if accepted {
            self.presets.operation = operation;
            self.presets.busy = true;
            self.presets.confirm = None;
            self.presets.notice = if saving {
                "Saving preset library..."
            } else {
                "Loading preset library..."
            }
            .into();
        } else {
            self.presets.notice =
                "Storage command not accepted. Nothing changed; retry explicitly.".into();
        }
        cx.notify();
    }
    fn save_preset(&mut self, cx: &mut Context<Self>) {
        let Some(mut input) = self.presets.baseline.clone() else {
            return;
        };
        match self.current_event(cx) {
            Ok(event) => {
                input.entries.push(EventPreset {
                    name: self.presets.name.read(cx).value().to_string(),
                    event,
                });
                self.preset_command(Some(input), cx);
            }
            Err(error) => {
                self.presets.notice = error;
                cx.notify();
            }
        }
    }
    fn preset_action(&mut self, action: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.loading || self.presets.busy || !self.valid(cx) {
            return;
        }
        let Some(name) = self.presets.selected.read(cx).selected_value().cloned() else {
            return;
        };
        let Some(mut input) = self.presets.baseline.clone() else {
            return;
        };
        let Some(index) = input.entries.iter().position(|preset| preset.name == name) else {
            return;
        };
        let confirmation = (name, action);
        if self.presets.confirm.as_ref() != Some(&confirmation) {
            self.presets.confirm = Some(confirmation);
            self.presets.notice = if action == "delete" { "Confirm deletion of this saved preset. Current editor is retained." }
                else { "Confirm replacement of the current message with this preset. Nothing will be sent." }.into();
            cx.notify();
            return;
        }
        self.presets.confirm = None;
        if action == "delete" {
            input.entries.remove(index);
            self.preset_command(Some(input), cx);
        } else {
            let event = input.entries.remove(index).event;
            let message = match event {
                LiveServiceEvent::WebSocket { payload } => {
                    let (frame, encoding, message) = match payload {
                        WebSocketServicePayload::Text { content } => {
                            ("Text", PayloadEncoding::Text, content)
                        }
                        WebSocketServicePayload::Binary { bytes } => (
                            "Binary",
                            PayloadEncoding::Hex,
                            bytes
                                .iter()
                                .map(|byte| format!("{byte:02X}"))
                                .collect::<Vec<_>>()
                                .join(" "),
                        ),
                    };
                    self.frame = frame;
                    self.encoding = encoding;
                    self.frame_select.update(cx, |select, cx| {
                        select.set_selected_value(&frame, window, cx)
                    });
                    self.encoding_select.update(cx, |select, cx| {
                        select.set_items(
                            SearchableVec::new(if frame == "Binary" {
                                vec!["Hex"]
                            } else {
                                vec!["Text", "JSON"]
                            }),
                            window,
                            cx,
                        );
                        select.set_selected_value(&encoding.label(), window, cx);
                    });
                    message
                }
                LiveServiceEvent::Sse { message, event, id } => {
                    self.name
                        .update(cx, |input, cx| input.set_value(event, window, cx));
                    self.event_id
                        .update(cx, |input, cx| input.set_value(id, window, cx));
                    message
                }
                LiveServiceEvent::SocketIo {
                    message,
                    event,
                    attachments,
                } => {
                    self.name
                        .update(cx, |input, cx| input.set_value(event, window, cx));
                    self.attachments = attachments
                        .into_iter()
                        .enumerate()
                        .map(|(index, bytes)| BinaryAttachment {
                            name: format!("preset-attachment-{}", index + 1),
                            bytes,
                        })
                        .collect();
                    message
                }
            };
            self.message
                .update(cx, |input, cx| input.set_value(message, window, cx));
            self.generation = self.generation.wrapping_add(1);
            self.presets.notice =
                "Preset loaded into the editor. Receiver scope unchanged; nothing sent.".into();
            cx.notify();
        }
    }
    pub(super) fn render_presets(&self, cx: &Context<Self>) -> impl IntoElement {
        let disabled = self.pending || self.loading || self.presets.busy || !self.valid(cx);
        let confirmation = self.presets.confirm.as_ref().map(|(_, action)| *action);
        v_flex().gap_1()
            .child(h_flex().gap_1().items_center().flex_wrap()
                .child(Label::new(tr("Event presets")).text_sm())
                .child(Button::new("service-presets-reload").small().label(tr("Reload")).disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.preset_command(None, cx)))))
            .child(h_flex().gap_1().items_center().flex_wrap()
                .child(div().w(px(200.)).child(Input::new(&self.presets.name).disabled(disabled)))
                .child(Button::new("service-presets-save").small().label(tr("Save current as new"))
                    .disabled(disabled || self.presets.baseline.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.save_preset(cx)))))
            .child(h_flex().gap_1().items_center().flex_wrap()
                .child(div().w(px(200.)).child(Select::new(&self.presets.selected).disabled(disabled)))
                .child(Button::new("service-presets-apply").small()
                    .label(if confirmation == Some("apply") { "Confirm replace" } else { "Replace editor" })
                    .disabled(disabled || self.presets.selected.read(cx).selected_value().is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.preset_action("apply", window, cx))))
                .child(Button::new("service-presets-delete").small()
                    .label(if confirmation == Some("delete") { "Confirm delete" } else { "Delete" })
                    .disabled(disabled || self.presets.selected.read(cx).selected_value().is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.preset_action("delete", window, cx))))
                .when(confirmation.is_some(), |row| row.child(
                    Button::new("service-presets-cancel").small().label(tr("Cancel"))
                        .disabled(disabled).on_click(cx.listener(|this, _, _, cx| {
                            this.presets.confirm = None;
                            this.presets.notice = "Preset action cancelled; editor and library unchanged.".into();
                            cx.notify();
                        })))))
            .child(Label::new("Private plaintext included in workspace archives. No peer IDs or client configuration saved. Up to 16 presets; encoded limits: 64 KiB each / 256 KiB total.").text_xs().whitespace_normal())
    }

    pub(super) fn render_preset_notice(&self) -> impl IntoElement {
        div().id("service-preset-feedback").w_full().h_auto().max_h(px(48.)).flex_shrink_0()
            .overflow_y_scrollbar()
            .child(Label::new(self.presets.notice.clone()).text_sm().whitespace_normal())
    }
}
impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn apply_service_event_presets(
        &mut self,
        operation: uuid::Uuid,
        result: Result<SavedEventPresets, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self
            .service_event_composer
            .as_ref()
            .and_then(WeakEntity::upgrade)
        else {
            return;
        };
        if view.read(cx).presets.operation != operation
            || view.read(cx).workspace != self.workspaces.identity()
        {
            return;
        }
        let _ = cx.update_window(self.window_handle, |_, window, cx| view.update(cx, |view, cx| {
            view.presets.busy = false;
            view.presets.confirm = None;
            match result {
                Ok(input) => {
                    let selected = view.presets.selected.read(cx).selected_value().cloned();
                    view.presets.selected.update(cx, |state, cx| {
                        state.set_items(SearchableVec::new(input.entries.iter().map(|preset| preset.name.clone()).collect::<Vec<_>>()), window, cx);
                        state.set_selected_index(None, window, cx);
                        if let Some(selected) = selected.filter(|name| input.entries.iter().any(|preset| &preset.name == name)) {
                            state.set_selected_value(&selected, window, cx);
                        }
                    });
                    view.presets.baseline = Some(input);
                    view.presets.notice = "Current preset library loaded. Message editor retained; nothing sent.".into();
                }
                Err(error) => {
                    view.presets.baseline = None;
                    view.presets.notice = format!("{error}. Editor retained. Reload to reconcile before saving; no automatic retry.");
                }
            }
            cx.notify();
        }));
        cx.notify();
    }
}
