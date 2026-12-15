use super::*;
use rustman_application::domain::request::{ProtocolDefinition, RequestDefinition};

fn socket_definition(definition: &RequestDefinition, udp: bool) -> Option<&SocketDraft> {
    match (&definition.protocol, udp) {
        (ProtocolDefinition::Tcp(draft), false) | (ProtocolDefinition::Udp(draft), true) => {
            Some(draft)
        }
        _ => None,
    }
}

fn new_socket_session_id() -> SessionId {
    SessionId::new(format!("socket-{}", ExecutionId::new())).expect("generated socket session id")
}

fn choose_socket_request_id(
    ids: &[String],
    selected: Option<&str>,
    stored: Option<&str>,
    creating: Option<&[String]>,
) -> Option<String> {
    let selected = selected.filter(|id| ids.iter().any(|candidate| candidate == id));
    if let Some(baseline) = creating {
        return selected
            .filter(|id| !baseline.iter().any(|previous| previous == id))
            .map(str::to_string);
    }
    selected
        .or_else(|| stored.filter(|id| ids.iter().any(|candidate| candidate == id)))
        .map(str::to_string)
        .or_else(|| ids.first().cloned())
}

impl RustmanAppView {

    pub(in crate::gui::views::app_view) fn edit_socket_variables(
        &mut self,
        udp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::{dialog::DialogButtonProps, label::Label, WindowExt as _};
        let Some(request) = self.native_realtime_request(socket_mode(udp)) else {
            self.set_local_error_message("Create a request before editing its variables", cx);
            return;
        };
        let request_id = request.id.clone();
        let input = cx.new(|cx| input_rows::InputRowsEditor::new(&request.definition.variables, window, cx));
        let view = cx.entity().clone();
        window.open_alert_dialog(cx, move |dialog, window, _| {
            let input_for_save = input.clone();
            let view = view.clone();
            let request_id = request_id.clone();
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(680.));
            layout.frame(dialog).title(Label::new(tr("Request variables")))
                .child(Label::new("Enabled request variables override the selected environment. Changes apply only to this request.").whitespace_normal())
                .child(layout.pane(px(260.)).child(input.clone()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| {
                    let value = input_for_save.read(cx).value(cx);
                    view.update(cx, |this, cx| {
                        let rows = match value {
                            Ok(rows) => rows,
                            Err(error) => { this.set_local_error_message(error, cx); return false; }
                        };
                        this.queue_gui_intent(GuiIntent::SetRequestVariables {
                            request_id: request_id.clone(),
                            variables: rows.into_iter().map(|row| KeyValueItem { key: row.key, value: row.value, enabled: row.enabled }).collect(),
                        }, cx)
                    })
                })
        });
    }

    pub(in crate::gui::views::app_view) fn unbound_socket_draft(
        &self,
        udp: bool,
        cx: &App,
    ) -> SocketDraft {
        if self.socket_state(udp).request_id.is_some() {
            SocketDraft::default()
        } else {
            self.socket_state(udp).draft(cx)
        }
    }

    pub(in crate::gui::views::app_view) fn socket_request_update(
        &self,
        udp: bool,
        cx: &App,
    ) -> Option<GuiIntent> {
        let socket = self.socket_state(udp);
        Some(GuiIntent::SetSocketRequest {
            request_id: socket.request_id.clone()?,
            udp,
            draft: Box::new(socket.draft(cx)),
        })
    }

    pub(in crate::gui::views::app_view) fn ensure_socket_request(
        &mut self,
        udp: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.socket_state(udp).request_id.is_some() {
            return true;
        }
        self.create_socket_request(udp, true, cx);
        false
    }

    pub(in crate::gui::views::app_view) fn create_socket_request(
        &mut self,
        udp: bool,
        preserve_input: bool,
        cx: &mut Context<Self>,
    ) {
        if self.socket_state(udp).creating.is_some() {
            return;
        }
        let draft = if preserve_input {
            self.socket_state(udp).draft(cx)
        } else {
            SocketDraft::default()
        };
        let baseline = self
            .view
            .requests
            .iter()
            .map(|request| request.id.clone())
            .collect();
        if self.queue_gui_intent(
            GuiIntent::CreateSocketRequest {
                udp,
                draft: Box::new(draft),
            },
            cx,
        ) {
            self.socket_state_mut(udp).creating = Some((baseline, preserve_input));
        }
    }

    pub(in crate::gui::views::app_view) fn socket_input_changed(
        &mut self,
        udp: bool,
        cx: &mut Context<Self>,
    ) {
        let socket = self.socket_state(udp);
        let draft = socket.draft(cx);
        if draft == socket.submitted {
            return;
        }
        if socket.request_id.is_none() {
            self.ensure_socket_request(udp, cx);
        } else if let Some(intent) = self.socket_request_update(udp, cx) {
            if self.queue_gui_intent(intent, cx) {
                self.socket_state_mut(udp).submitted = draft;
            }
        }
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn sync_socket_requests(&mut self, cx: &mut Context<Self>) {
        for udp in [false, true] {
            let socket = self.socket_state(udp);
            let previous_id = socket.request_id.clone();
            let creating = socket.creating.clone();
            let ids = self
                .view
                .requests
                .iter()
                .filter(|request| socket_definition(&request.definition, udp).is_some())
                .map(|request| request.id.clone())
                .collect::<Vec<_>>();
            let request = choose_socket_request_id(
                &ids,
                self.snapshot.sidebar.selected_request_id.as_deref(),
                previous_id
                    .as_deref()
                    .or(socket.preferred_request_id.as_deref()),
                creating.as_ref().map(|(ids, _)| ids.as_slice()),
            )
            .and_then(|id| self.view.request_by_id(&id))
            .map(|request| {
                (
                    request.id.clone(),
                    socket_definition(&request.definition, udp).unwrap().clone(),
                )
            });
            if creating.is_some() && request.is_none() {
                if self.snapshot.status.last_error.is_some() {
                    self.socket_state_mut(udp).creating = None;
                    self.realtime
                        .native_request_save_pending
                        .remove(&socket_mode(udp));
                }
                continue;
            }
            let (request_id, mut draft) = match request {
                Some((id, draft)) => (Some(id), draft),
                None if previous_id.is_some() => (None, SocketDraft::default()),
                None => continue,
            };
            if request_id == previous_id {
                // Do not hydrate older acknowledgement snapshots over newer editor input.
                continue;
            }
            let preserve_input = creating.as_ref().is_some_and(|(_, preserve)| *preserve);
            if preserve_input {
                draft = self.socket_state(udp).draft(cx);
            }
            let old_id = self.socket_state(udp).id.clone();
            if self.protocol.sessions.snapshot(&old_id).is_some() {
                if let Err(error) = self
                    .protocol
                    .sessions
                    .send(ProtocolCommand::Disconnect { session_id: old_id })
                {
                    self.set_local_error_message(error.user_message(), cx);
                    continue;
                }
            }
            let socket = self.socket_state_mut(udp);
            socket.id = new_socket_session_id();
            socket.request_id = request_id.clone();
            socket.preferred_request_id = None;
            socket.creating = None;
            socket.submitted = draft.clone();
            socket.state = ConnectionState::Disconnected;
            socket.status = socket_status(udp, socket.state).into();
            socket.pending = None;
            socket.connected_address.clear();
            socket.logs.clear();
            socket.stream_tools.update(cx, |view, cx| view.reset_request(cx));
            socket.tx = 0;
            socket.rx = 0;
            let inputs = [
                socket.address.clone(),
                socket.bind.clone(),
                socket.timeout.clone(),
            ];
            let payload = socket.payload.clone();
            let encoding = socket.encoding.clone();
            let values = [draft.address, draft.bind, draft.timeout_ms];
            let _ = cx.update_window(self.window_handle, |_, window, app| {
                for (input, value) in inputs.into_iter().zip(values) {
                    input.update(app, |state, cx| state.set_value(value, window, cx));
                }
                payload.update(app, |state, cx| state.set_value(draft.payload, window, cx));
                encoding.update(app, |state, cx| {
                    state.set_selected_index(
                        Some(
                            IndexPath::default()
                                .row(usize::from(draft.encoding == SocketEncoding::Hex)),
                        ),
                        window,
                        cx,
                    );
                });
            });
            if preserve_input {
                if let Some(intent) = self.socket_request_update(udp, cx) {
                    self.queue_gui_intent(intent, cx);
                }
            }
            if self
                .realtime
                .native_request_save_pending
                .remove(&socket_mode(udp))
            {
                if let Some(request_id) = request_id {
                    self.queue_gui_intent(GuiIntent::SaveRequest { request_id }, cx);
                }
            }
            self.schedule_gui_session_save(cx);
        }
    }

    pub(super) fn render_socket_request_tabs(
        &self,
        udp: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let requests = self
            .view
            .requests
            .iter()
            .filter(|request| socket_definition(&request.definition, udp).is_some())
            .collect::<Vec<_>>();
        let ids = requests
            .iter()
            .map(|request| request.id.clone())
            .collect::<Vec<_>>();
        let selected = ids
            .iter()
            .position(|id| Some(id) == self.socket_state(udp).request_id.as_ref())
            .unwrap_or(0);
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .flex_shrink_0()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div().flex_1().min_w_0().child(
                    self.workspace_tabs(
                        if udp { "udp-request-tabs" } else { "tcp-request-tabs" },
                        selected,
                    )
                    .menu(true)
                    .on_click(cx.listener(move |this, index: &usize, _, cx| {
                        if let Some(id) = ids.get(*index) {
                            this.select_request_id(id.clone(), cx);
                        }
                    }))
                    .children(requests.into_iter().map(|request| {
                        Tab::new().label(format!(
                            "{}{}",
                            request.name,
                            if request.is_dirty { "*" } else { "" }
                        ))
                    })),
                ),
            )
            .child(
                Button::new(("new-socket-request", usize::from(udp)))
                    .ghost()
                    .icon(IconName::Plus)
                    .disabled(self.socket_state(udp).creating.is_some())
                    .tooltip(tr("New request; switching requests closes the current socket"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.create_socket_request(udp, false, cx)
                    })),
            )
            .child(self.render_native_realtime_request_actions(socket_mode(udp), cx))
    }
}

pub(super) fn socket_mode(udp: bool) -> RealtimeMode {
    if udp {
        RealtimeMode::Udp
    } else {
        RealtimeMode::Tcp
    }
}
