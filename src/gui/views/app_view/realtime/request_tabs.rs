//! Shared authoring chrome for independently owned protocol editors.
use super::*;
use gpui_kit::component::{
    dialog::DialogButtonProps,
    input::Input,
    label::Label,
    menu::{DropdownMenu, PopupMenuItem},
    Disableable, WindowExt,
};
use rustman_application::domain::request::ProtocolDefinition;

fn matches_mode(protocol: &ProtocolDefinition, mode: RealtimeMode) -> bool {
    matches!(
        (protocol, mode),
        (ProtocolDefinition::Serial(_), RealtimeMode::Serial)
            | (ProtocolDefinition::Coap(_), RealtimeMode::Coap)
            | (ProtocolDefinition::Nats(_), RealtimeMode::Nats)
            | (ProtocolDefinition::Redis(_), RealtimeMode::Redis)
            | (ProtocolDefinition::Websocket(_), RealtimeMode::WebSocket)
            | (ProtocolDefinition::Sse(_), RealtimeMode::Sse)
            | (ProtocolDefinition::SocketIo(_), RealtimeMode::SocketIo)
            | (ProtocolDefinition::Mqtt(_), RealtimeMode::Mqtt)
    )
}

pub(in crate::gui::views::app_view) fn editor_request<'a>(
    snapshot: &'a GuiSnapshot,
    mode: RealtimeMode,
    preferred: Option<&String>,
    selection_changed: bool,
) -> Option<&'a crate::gui::snapshot::RequestItem> {
    let rows = &snapshot.sidebar.requests;
    let find = |id: Option<&String>| {
        rows.iter()
            .find(|r| Some(&r.id) == id && matches_mode(&r.definition.protocol, mode))
    };
    let selected = find(snapshot.sidebar.selected_request_id.as_ref());
    if selection_changed {
        selected.or_else(|| find(preferred))
    } else {
        find(preferred).or(selected)
    }
    .or_else(|| {
        rows.iter()
            .find(|r| matches_mode(&r.definition.protocol, mode))
    })
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn realtime_editor_request_id(
        &self,
        mode: RealtimeMode,
        cx: &App,
    ) -> Option<String> {
        match mode {
            RealtimeMode::Serial => self.serial.read(cx).request_id().cloned(),
            RealtimeMode::Coap => self.coap.read(cx).request_id().cloned(),
            RealtimeMode::Nats => self.nats.read(cx).request_id().cloned(),
            RealtimeMode::Redis => self.redis.read(cx).request_id().cloned(),
            RealtimeMode::WebSocket => self.view.requests.iter()
                .find(|r| r.id == self.rest.active_request_id && r.method == "WS")
                .map(|r| r.id.clone()),
            _ => self.native_realtime_request_id(mode).map(str::to_string),
        }
    }
    pub(in crate::gui::views::app_view) fn realtime_editor_busy(
        &self,
        mode: RealtimeMode,
        cx: &App,
    ) -> bool {
        if self.realtime.native_request_creation_pending.contains(&mode) {
            return true;
        }
        match mode {
            RealtimeMode::Serial => self.serial.read(cx).busy(),
            RealtimeMode::Coap => self.coap.read(cx).busy(),
            RealtimeMode::Nats => self.nats.read(cx).busy(),
            RealtimeMode::Redis => self.redis.read(cx).busy(),
            RealtimeMode::WebSocket => self.view.requests.iter().any(|r|
                r.method == "WS" && (r.is_pending || r.ws_is_connected)),
            RealtimeMode::Sse => self.realtime.sse.connection_state != ConnectionState::Disconnected,
            RealtimeMode::SocketIo => self.realtime.socketio.connection_state != ConnectionState::Disconnected,
            RealtimeMode::Mqtt => self.realtime.mqtt.connection_state != ConnectionState::Disconnected,
            RealtimeMode::Tcp => self.realtime.tcp.state != ConnectionState::Disconnected,
            RealtimeMode::Udp => self.realtime.udp.state != ConnectionState::Disconnected,
        }
    }
    fn realtime_editor_dirty(&self, mode: RealtimeMode, cx: &App) -> bool {
        if mode == RealtimeMode::Serial {
            self.serial.read(cx).dirty(cx)
        } else if mode == RealtimeMode::Nats {
            self.nats.read(cx).dirty(cx)
        } else if mode == RealtimeMode::Redis {
            self.redis.read(cx).dirty(cx)
        } else if mode == RealtimeMode::Coap {
            self.coap.read(cx).dirty(cx)
        } else if mode == RealtimeMode::WebSocket {
            use rustman_application::domain::request::ProtocolDefinition;
            match &self.active_request().definition.protocol {
                ProtocolDefinition::Websocket(saved) => self.current_websocket_payload(cx)
                    .map(|payload| payload != saved.payload
                        || self.realtime.websocket_encoding != saved.payload_encoding).unwrap_or(true),
                _ => false,
            }
        } else {
            let baseline = &self.realtime.native_draft_baseline;
            let mut current = baseline.clone();
            super::draft_sync::merge_snapshot(mode, &mut current, baseline, &self.realtime.store.drafts);
            current != *baseline
        }
    }
    fn flush_realtime_editor(&mut self, mode: RealtimeMode, cx: &mut Context<Self>) -> bool {
        if !matches!(mode, RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::Nats | RealtimeMode::Redis) {
            return if mode == RealtimeMode::WebSocket { self.queue_websocket_payload(true, cx) } else { self.queue_native_realtime_update(mode, cx) };
        }
        let result = if mode == RealtimeMode::Serial {
            self.serial.update(cx, |view, cx| view.flush(cx))
        } else if mode == RealtimeMode::Nats {
            self.nats.update(cx, |view, cx| view.flush(cx))
        } else if mode == RealtimeMode::Redis {
            self.redis.update(cx, |view, cx| view.flush(cx))
        } else {
            self.coap.update(cx, |view, cx| view.flush(cx))
        };
        if let Err(error) = result {
            self.set_local_error_message(error, cx);
            false
        } else {
            true
        }
    }
    pub(in crate::gui::views::app_view) fn new_realtime_editor_request(
        &mut self,
        mode: RealtimeMode,
        cx: &mut Context<Self>,
    ) {
        if self.realtime_editor_busy(mode, cx) {
            self.set_local_error_message("Stop the active operation before creating a request", cx);
            return;
        }
        if !matches!(mode, RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::Nats | RealtimeMode::Redis) {
            if self.realtime_editor_request_id(mode, cx).is_some() {
                if !self.flush_realtime_editor(mode, cx) { return; }
            } else if self.realtime_editor_dirty(mode, cx) {
                self.save_native_realtime_request(mode, cx);
                return;
            }
            let intent = match mode {
                RealtimeMode::WebSocket => GuiIntent::CreateWebSocketRequest,
                RealtimeMode::Sse => GuiIntent::CreateSseRequestWithUrl { url: String::new() },
                RealtimeMode::SocketIo => GuiIntent::CreateSocketIoRequestWithUrl { url: String::new() },
                RealtimeMode::Mqtt => GuiIntent::CreateMqttRequestWithUrl { url: String::new() },
                _ => return,
            };
            self.queue_gui_intent(intent, cx);
            return;
        }
        if self.realtime_editor_request_id(mode, cx).is_none() && self.realtime_editor_dirty(mode, cx) {
            self.set_local_error_message(
                "Save the current draft before opening another request",
                cx,
            );
            return;
        }
        let base = format!("Untitled {} Request", mode.label());
        let mut name = base.clone();
        let mut suffix = 2;
        while self.view.requests.iter().any(|r| r.name == name) {
            name = format!("{base} {suffix}");
            suffix += 1;
        }
        if mode == RealtimeMode::Serial {
            self.serial
                .update(cx, |view, cx| view.new_request(name, cx));
        } else if mode == RealtimeMode::Nats {
            self.nats.update(cx, |view, cx| view.new_request(name, cx));
        } else if mode == RealtimeMode::Redis {
            self.redis.update(cx, |view, cx| view.new_request(name, cx));
        } else {
            self.coap.update(cx, |view, cx| view.new_request(name, cx));
        }
    }
    pub(in crate::gui::views::app_view) fn close_realtime_editor_request(
        &mut self,
        mode: RealtimeMode,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.realtime_editor_busy(mode, cx) {
            self.set_local_error_message(
                "Stop the active operation or connection before closing requests",
                cx,
            );
            return;
        }
        if let Some(request) = self.view.request_by_id(&id) {
            let dirty = request.is_dirty
                || (self.realtime_editor_request_id(mode, cx).as_ref() == Some(&id)
                    && self.realtime_editor_dirty(mode, cx));
            self.close_rest_request_tab(id, request.name.clone(), dirty, window, cx);
        }
    }
    pub(in crate::gui::views::app_view) fn rename_realtime_editor_request(
        &mut self,
        mode: RealtimeMode,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.realtime_editor_busy(mode, cx) { return; }
        let Some(request) = self.view.request_by_id(&id) else {
            return;
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(request.name.clone())
                .localized_placeholder("Request name", window, cx)
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        let view = cx.entity();
        window.open_alert_dialog(cx, move |dialog, window, _| {
            let input_for_save = input.clone();
            let view = view.clone();
            let id = id.clone();
            ui_layout::DialogLayout::new(window.viewport_size(), px(440.))
                .frame(dialog)
                .title(Label::new(tr("Rename request")))
                .child(Input::new(&input).w_full())
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .ok_text(tr("Rename"))
                        .cancel_text(tr("Cancel")),
                )
                .on_ok(move |_, window, cx| {
                    let name = input_for_save.read(cx).value().trim().to_string();
                    view.update(cx, |this, cx| {
                        if name.is_empty() || name.len() > 128 {
                            this.set_local_error_message(
                                "Request name must contain 1-128 bytes",
                                cx,
                            );
                            return false;
                        }
                        if this.realtime_editor_busy(mode, cx) { return false; }
                        if matches!(mode, RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::Nats | RealtimeMode::Redis)
                            && this.realtime_editor_request_id(mode, cx).as_ref() == Some(&id) {
                            let result = if mode == RealtimeMode::Serial {
                                this.serial
                                    .update(cx, |view, cx| view.rename(name, window, cx))
                            } else if mode == RealtimeMode::Nats {
                                this.nats.update(cx, |view, cx| view.rename(name, window, cx))
                            } else if mode == RealtimeMode::Redis {
                                this.redis.update(cx, |view, cx| view.rename(name, window, cx))
                            } else {
                                this.coap
                                    .update(cx, |view, cx| view.rename(name, window, cx))
                            };
                            if let Err(error) = result {
                                this.set_local_error_message(error, cx);
                                return false;
                            }
                            true
                        } else {
                            this.queue_gui_intent(
                                GuiIntent::RenameRequest {
                                    request_id: id.clone(),
                                    name,
                                },
                                cx,
                            )
                        }
                    })
                })
        });
    }
    pub(in crate::gui::views::app_view) fn render_realtime_request_tabs(
        &self,
        mode: RealtimeMode,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let rows = self
            .view
            .requests
            .iter()
            .filter(|r| matches_mode(&r.definition.protocol, mode))
            .collect::<Vec<_>>();
        let active = self.realtime_editor_request_id(mode, cx);
        let selected = rows
            .iter()
            .position(|r| Some(&r.id) == active.as_ref())
            .unwrap_or(0);
        let ids = rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        let busy = self.realtime_editor_busy(mode, cx);
        let dirty = self.realtime_editor_dirty(mode, cx);
        let tabs = self
            .workspace_tabs(
                match mode {
                    RealtimeMode::Serial => "serial-request-tabs",
                    RealtimeMode::Coap => "coap-request-tabs",
                    RealtimeMode::Nats => "nats-request-tabs",
                    RealtimeMode::Redis => "redis-request-tabs",
                    RealtimeMode::WebSocket => "websocket-request-tabs",
                    RealtimeMode::Sse => "sse-request-tabs",
                    RealtimeMode::SocketIo => "socketio-request-tabs",
                    RealtimeMode::Mqtt => "mqtt-request-tabs",
                    _ => "realtime-request-tabs",
                },
                selected,
            )
            .menu(true)
            .on_click(cx.listener(move |this, index: &usize, _, cx| {
                if this.realtime_editor_busy(mode, cx) {
                    this.set_local_error_message(
                        "Stop the active operation or connection before switching requests",
                        cx,
                    );
                    return;
                }
                if let Some(id) = ids.get(*index) {
                    if this.realtime_editor_request_id(mode, cx).as_ref() != Some(id) {
                        this.select_request_id(id.clone(), cx);
                    }
                }
            }))
            .when(rows.is_empty(), |tabs| {
                tabs.child(Tab::new().label(if dirty {
                    "Unsaved request*"
                } else {
                    tr("New request")
                }))
            })
            .children(rows.into_iter().enumerate().map(|(index, request)| {
                let id = request.id.clone();
                let close_id = id.clone();
                let actions = cx.entity();
                let focus = self.focus_handle.clone();
                Tab::new()
                    .label(format!(
                        "{}{}",
                        request.name,
                        if request.is_dirty || (Some(&id) == active.as_ref() && dirty) {
                            "*"
                        } else {
                            ""
                        }
                    ))
                    .suffix(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(("standalone-request-actions", index))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Ellipsis)
                                    .disabled(busy)
                                    .tooltip(tr("Request actions"))
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopRight,
                                        workspace_menu(focus, move |menu, _, _| {
                                            let rename_view = actions.clone();
                                            let rename_id = id.clone();
                                            let duplicate_view = actions.clone();
                                            let duplicate_id = id.clone();
                                            menu.item(
                                                PopupMenuItem::new(tr("Rename"))
                                                    .icon(IconName::Replace)
                                                    .on_click(move |_, window, cx| {
                                                        rename_view.update(cx, |this, cx| {
                                                            this.rename_realtime_editor_request(
                                                                mode,
                                                                rename_id.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        })
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(tr("Duplicate"))
                                                    .icon(IconName::Copy)
                                                    .on_click(move |_, _, cx| {
                                                        duplicate_view.update(cx, |this, cx| {
                                                            if this.flush_realtime_editor(mode, cx) {
                                                                this.queue_gui_intent(
                                                                    GuiIntent::DuplicateRequest {
                                                                        request_id: duplicate_id
                                                                            .clone(),
                                                                    },
                                                                    cx,
                                                                );
                                                            }
                                                        })
                                                    }),
                                            )
                                        }),
                                    ),
                            )
                            .child(
                                Button::new(("standalone-close", index))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .disabled(busy)
                                    .tooltip(tr("Close request; saved request remains in Collections"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.close_realtime_editor_request(
                                            mode,
                                            close_id.clone(),
                                            window,
                                            cx,
                                        )
                                    })),
                            ),
                    )
            }));
        h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .child(div().flex_1().min_w_0().child(tabs))
            .child(
                Button::new("standalone-new")
                    .ghost()
                    .icon(IconName::Plus)
                    .disabled(busy)
                    .tooltip(tr("New request"))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.new_realtime_editor_request(mode, cx)),
                    ),
            )
    }
}
