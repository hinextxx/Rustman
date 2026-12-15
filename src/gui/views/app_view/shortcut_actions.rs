use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SendShortcutTarget {
    Serial,
    Coap,
    Nats,
    Redis,
    Rest,
    Graphql,
    WebSocketConnect,
    WebSocketMessage,
    SseToggle,
    SocketIoConnect,
    SocketIoEmit,
    MqttConnect,
    MqttPublish,
    Socket(bool),
    IndustrialOperation,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabShortcutTarget {
    Rest,
    Graphql,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveShortcutTarget {
    Serial,
    Coap,
    Nats,
    Redis,
    Rest,
    Graphql,
    WebSocket,
    NativeRealtime,
    GuiDraft,
}

fn save_shortcut_target(module: AppModule, mode: RealtimeMode) -> SaveShortcutTarget {
    match module {
        AppModule::Rest => SaveShortcutTarget::Rest,
        AppModule::Graphql => SaveShortcutTarget::Graphql,
        AppModule::Realtime if mode == RealtimeMode::WebSocket => SaveShortcutTarget::WebSocket,
        AppModule::Realtime if mode == RealtimeMode::Serial => SaveShortcutTarget::Serial,
        AppModule::Realtime if mode == RealtimeMode::Coap => SaveShortcutTarget::Coap,
        AppModule::Realtime if mode == RealtimeMode::Nats => SaveShortcutTarget::Nats,
        AppModule::Realtime if mode == RealtimeMode::Redis => SaveShortcutTarget::Redis,
        AppModule::Realtime => SaveShortcutTarget::NativeRealtime,
        AppModule::Grpc
        | AppModule::NetworkServices
        | AppModule::Industrial
        | AppModule::IndustrialServices
        | AppModule::Settings => SaveShortcutTarget::GuiDraft,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabDirection {
    Next,
    Previous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndpointFocusTarget {
    Serial,
    Coap,
    Nats,
    Redis,
    Rest,
    Graphql,
    WebSocket,
    Sse,
    SocketIo,
    Mqtt,
    Socket(bool),
    Industrial,
    None,
}

fn endpoint_focus_target(module: AppModule, realtime_mode: RealtimeMode) -> EndpointFocusTarget {
    match module {
        AppModule::Rest => EndpointFocusTarget::Rest,
        AppModule::Graphql => EndpointFocusTarget::Graphql,
        AppModule::Realtime => match realtime_mode {
            RealtimeMode::WebSocket => EndpointFocusTarget::WebSocket,
            RealtimeMode::Sse => EndpointFocusTarget::Sse,
            RealtimeMode::SocketIo => EndpointFocusTarget::SocketIo,
            RealtimeMode::Mqtt => EndpointFocusTarget::Mqtt,
            RealtimeMode::Tcp => EndpointFocusTarget::Socket(false),
            RealtimeMode::Udp => EndpointFocusTarget::Socket(true),
            RealtimeMode::Serial => EndpointFocusTarget::Serial,
            RealtimeMode::Coap => EndpointFocusTarget::Coap,
            RealtimeMode::Nats => EndpointFocusTarget::Nats,
            RealtimeMode::Redis => EndpointFocusTarget::Redis,
        },
        AppModule::Industrial => EndpointFocusTarget::Industrial,
        AppModule::NetworkServices
        | AppModule::IndustrialServices
        | AppModule::Grpc
        | AppModule::Settings => EndpointFocusTarget::None,
    }
}

fn adjacent_tab_index(current: usize, tab_count: usize, direction: TabDirection) -> Option<usize> {
    if tab_count <= 1 {
        return None;
    }
    let current = current.min(tab_count - 1);
    Some(match direction {
        TabDirection::Next => (current + 1) % tab_count,
        TabDirection::Previous if current == 0 => tab_count - 1,
        TabDirection::Previous => current - 1,
    })
}

fn tab_shortcut_target(module: AppModule) -> TabShortcutTarget {
    match module {
        AppModule::Rest => TabShortcutTarget::Rest,
        AppModule::Graphql => TabShortcutTarget::Graphql,
        AppModule::Realtime
        | AppModule::NetworkServices
        | AppModule::Industrial
        | AppModule::IndustrialServices
        | AppModule::Grpc
        | AppModule::Settings => TabShortcutTarget::None,
    }
}

fn send_shortcut_target(
    module: AppModule,
    realtime_mode: RealtimeMode,
    websocket_connected: bool,
    socketio_state: ConnectionState,
    mqtt_state: ConnectionState,
) -> SendShortcutTarget {
    match module {
        AppModule::Rest => SendShortcutTarget::Rest,
        AppModule::Graphql => SendShortcutTarget::Graphql,
        AppModule::Realtime => match realtime_mode {
            RealtimeMode::WebSocket if websocket_connected => SendShortcutTarget::WebSocketMessage,
            RealtimeMode::WebSocket => SendShortcutTarget::WebSocketConnect,
            RealtimeMode::Sse => SendShortcutTarget::SseToggle,
            RealtimeMode::SocketIo if socketio_state == ConnectionState::Connected => {
                SendShortcutTarget::SocketIoEmit
            }
            RealtimeMode::SocketIo => SendShortcutTarget::SocketIoConnect,
            RealtimeMode::Mqtt if mqtt_state == ConnectionState::Connected => {
                SendShortcutTarget::MqttPublish
            }
            RealtimeMode::Mqtt => SendShortcutTarget::MqttConnect,
            RealtimeMode::Tcp => SendShortcutTarget::Socket(false),
            RealtimeMode::Udp => SendShortcutTarget::Socket(true),
            RealtimeMode::Serial => SendShortcutTarget::Serial,
            RealtimeMode::Coap => SendShortcutTarget::Coap,
            RealtimeMode::Nats => SendShortcutTarget::Nats,
            RealtimeMode::Redis => SendShortcutTarget::Redis,
        },
        AppModule::Industrial => SendShortcutTarget::IndustrialOperation,
        AppModule::NetworkServices | AppModule::IndustrialServices => SendShortcutTarget::None,
        AppModule::Grpc | AppModule::Settings => SendShortcutTarget::None,
    }
}

impl RustmanAppView {
    pub(super) fn handle_shortcuts_help(
        &mut self,
        _: &crate::gui::actions::ShowShortcuts,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_shortcuts_help(cx);
    }

    pub(super) fn open_shortcuts_help(&self, cx: &mut Context<Self>) {
        use gpui_kit::component::{kbd::Kbd, label::Label};
        self.open_deferred_dialog(cx, |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(640.));
            layout.frame(dialog).title(tr("Keyboard shortcuts"))
                .child(Label::new(tr("Shortcuts follow the active module. Tab and Shift-Tab move between native controls; code editors indent instead. Control-Tab / Control-Shift-Tab leave editors in dialogs. Escape dismisses menus and dialogs; Enter confirms a focused control.")).whitespace_normal().text_sm())
                .child(layout.scrolling_form(px(360.)).gap_2().children(
                    crate::gui::actions::shortcut_help_actions().into_iter().enumerate().filter_map(|(index, (label, action))| {
                        Kbd::binding_for_action(action.as_ref(), None, window).map(|key| {
                            h_flex().w_full().flex_shrink_0().items_center().justify_between()
                                .child(Label::new(tr(label)).id(("shortcut-help-label", index)).text_sm()).child(key)
                        })
                    })
                ))
        });
    }

    pub(super) fn handle_reload_shortcut(
        &mut self,
        _: &crate::gui::actions::Reload,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.queue_gui_intent(GuiIntent::ReloadFromDisk, cx);
    }

    pub(super) fn handle_open_rest(
        &mut self,
        _: &crate::gui::actions::OpenRest,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_module(AppModule::Rest, cx);
    }

    pub(super) fn handle_open_graphql(
        &mut self,
        _: &crate::gui::actions::OpenGraphql,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_module(AppModule::Graphql, cx);
    }

    pub(super) fn handle_open_realtime(
        &mut self,
        _: &crate::gui::actions::OpenRealtime,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_module(AppModule::Realtime, cx);
    }

    pub(super) fn handle_open_network_services(
        &mut self,
        _: &crate::gui::actions::OpenNetworkServices,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_module(AppModule::NetworkServices, cx);
    }

    pub(super) fn handle_open_industrial(
        &mut self,
        _: &crate::gui::actions::OpenIndustrial,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_module(AppModule::Industrial, cx);
    }

    pub(super) fn handle_open_industrial_services(
        &mut self,
        _: &crate::gui::actions::OpenIndustrialServices,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_module(AppModule::IndustrialServices, cx);
    }

    pub(super) fn handle_open_settings(
        &mut self,
        _: &crate::gui::actions::OpenSettings,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_module(AppModule::Settings, cx);
    }

    pub(super) fn handle_save_shortcut(
        &mut self,
        _: &crate::gui::actions::Save,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.save_runner_workspace(cx) { return; }
        if self.active_module == AppModule::Grpc {
            self.grpc.update(cx, |view, cx| view.save(cx));
            return;
        }
        match save_shortcut_target(self.active_module, self.realtime.mode) {
            SaveShortcutTarget::Serial => self.serial.update(cx, |view,cx| view.save(cx)),
            SaveShortcutTarget::Coap => self.coap.update(cx, |view,cx| view.save(cx)),
            SaveShortcutTarget::Nats => self.nats.update(cx, |view,cx| view.save(cx)),
            SaveShortcutTarget::Redis => self.redis.update(cx, |view,cx| view.save(cx)),
            SaveShortcutTarget::Rest => self.save_active_rest_request(cx),
            SaveShortcutTarget::Graphql => self.save_active_graphql_request(cx),
            SaveShortcutTarget::WebSocket => self.save_active_websocket_request(cx),
            SaveShortcutTarget::NativeRealtime => {
                self.save_native_realtime_request(self.realtime.mode, cx)
            }
            SaveShortcutTarget::GuiDraft => self.save_gui_session_now(cx),
        }
    }

    pub(super) fn handle_send_shortcut(
        &mut self,
        _: &crate::gui::actions::Send,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_send_shortcut(cx);
    }

    pub(super) fn handle_new_tab_shortcut(
        &mut self,
        _: &crate::gui::actions::NewTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_module == AppModule::Realtime && !matches!(self.realtime.mode, RealtimeMode::Tcp | RealtimeMode::Udp) {
            self.new_realtime_editor_request(self.realtime.mode, cx);
            return;
        }
        if self.active_module == AppModule::Grpc {
            self.grpc.update(cx, |view, cx| view.new_request(cx));
            return;
        }
        if self.active_module == AppModule::Realtime
            && matches!(self.realtime.mode, RealtimeMode::Tcp | RealtimeMode::Udp)
        {
            self.create_socket_request(self.realtime.mode == RealtimeMode::Udp, false, cx);
            return;
        }
        match tab_shortcut_target(self.active_module) {
            TabShortcutTarget::Rest => {
                self.queue_gui_intent(GuiIntent::CreateRequest, cx);
            }
            TabShortcutTarget::Graphql => self.create_graphql_draft(window, cx),
            TabShortcutTarget::None => {
                self.set_local_toast_message("The active module does not use request tabs", cx)
            }
        }
    }

    pub(super) fn handle_close_tab_shortcut(
        &mut self,
        _: &crate::gui::actions::CloseTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_module == AppModule::Rest && self.runner.as_ref().is_some_and(|r| r.active) {
            if self.has_unsaved_scenario(cx) {
                self.set_local_toast_message("Save or discard the scenario before closing Runner", cx);
            } else if let Some(r) = self.runner.as_mut() {
                r.active = false;
                cx.notify();
            }
            return;
        }
        if self.active_module == AppModule::Realtime && !matches!(self.realtime.mode, RealtimeMode::Tcp | RealtimeMode::Udp) {
            if let Some(id) = self.realtime_editor_request_id(self.realtime.mode, cx) {
                self.close_realtime_editor_request(self.realtime.mode, id, window, cx);
            }
            return;
        }
        if self.active_module == AppModule::Realtime
            && matches!(self.realtime.mode, RealtimeMode::Tcp | RealtimeMode::Udp)
        {
            self.close_native_realtime_request(self.realtime.mode, window, cx);
            return;
        }
        match tab_shortcut_target(self.active_module) {
            TabShortcutTarget::Rest => {
                let request_id = self.rest.active_request_id.clone();
                let request = self.active_request();
                let request_name = if request.name.trim().is_empty() {
                    "Untitled Request".to_string()
                } else {
                    request.name.clone()
                };
                let is_dirty = self
                    .view
                    .request_tabs
                    .iter()
                    .find(|tab| tab.id == request_id)
                    .is_some_and(|tab| tab.is_dirty);
                self.close_rest_request_tab(request_id, request_name, is_dirty, window, cx);
            }
            TabShortcutTarget::Graphql => {
                self.close_graphql_draft(self.graphql.active_draft_index, window, cx);
            }
            TabShortcutTarget::None => {
                self.set_local_toast_message("The active module does not use request tabs", cx)
            }
        }
    }

    pub(super) fn handle_next_tab_shortcut(
        &mut self,
        _: &crate::gui::actions::NextTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_request_tab(TabDirection::Next, window, cx);
    }

    pub(super) fn handle_previous_tab_shortcut(
        &mut self,
        _: &crate::gui::actions::PreviousTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_request_tab(TabDirection::Previous, window, cx);
    }

    fn navigate_request_tab(
        &mut self,
        direction: TabDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_module == AppModule::Realtime && !matches!(self.realtime.mode, RealtimeMode::Tcp | RealtimeMode::Udp) {
            if self.realtime_editor_busy(self.realtime.mode, cx) {
                self.set_local_error_message("Stop the active operation before switching requests", cx);
                return;
            }
            let ids = self.view.requests.iter().filter(|r| r.method.eq_ignore_ascii_case(if self.realtime.mode == RealtimeMode::WebSocket { "WS" } else { self.realtime.mode.label() }))
                .map(|r| r.id.clone()).collect::<Vec<_>>();
            let active = self.realtime_editor_request_id(self.realtime.mode, cx);
            let current = ids.iter().position(|id| Some(id) == active.as_ref()).unwrap_or(0);
            if let Some(index) = adjacent_tab_index(current, ids.len(), direction) { self.select_request_id(ids[index].clone(), cx); }
            return;
        }
        if self.active_module == AppModule::Realtime
            && matches!(self.realtime.mode, RealtimeMode::Tcp | RealtimeMode::Udp)
        {
            let method = self.realtime.mode.label();
            let requests = self
                .view
                .requests
                .iter()
                .filter(|request| request.method == method)
                .collect::<Vec<_>>();
            let current = requests
                .iter()
                .position(|request| {
                    Some(request.id.as_str()) == self.native_realtime_request_id(self.realtime.mode)
                })
                .unwrap_or(0);
            if let Some(index) = adjacent_tab_index(current, requests.len(), direction) {
                self.select_request_id(requests[index].id.clone(), cx);
            }
            return;
        }
        let target = match tab_shortcut_target(self.active_module) {
            TabShortcutTarget::Rest => adjacent_tab_index(
                self.rest.active_request_tab_index,
                self.view.request_tabs.len(),
                direction,
            )
            .map(|index| (TabShortcutTarget::Rest, index)),
            TabShortcutTarget::Graphql => adjacent_tab_index(
                self.graphql.active_draft_index,
                self.graphql.drafts.len(),
                direction,
            )
            .map(|index| (TabShortcutTarget::Graphql, index)),
            TabShortcutTarget::None => {
                self.set_local_toast_message("The active module does not use request tabs", cx);
                return;
            }
        };

        match target {
            Some((TabShortcutTarget::Rest, index)) => self.set_active_request_by_tab(index, cx),
            Some((TabShortcutTarget::Graphql, index)) => {
                self.select_graphql_draft(index, window, cx)
            }
            Some((TabShortcutTarget::None, _)) => unreachable!(),
            None => self.set_local_toast_message("No other request tabs are open", cx),
        }
    }

    pub(super) fn handle_focus_endpoint_shortcut(
        &mut self,
        _: &crate::gui::actions::FocusEndpoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_module == AppModule::Grpc {
            self.grpc
                .update(cx, |view, cx| view.focus_endpoint(window, cx));
            return;
        }
        let input = match endpoint_focus_target(self.active_module, self.realtime.mode) {
            EndpointFocusTarget::Serial => self.serial.read(cx).device.clone(),
            EndpointFocusTarget::Coap => self.coap.read(cx).url.clone(),
            EndpointFocusTarget::Nats => self.nats.read(cx).url.clone(),
            EndpointFocusTarget::Redis => self.redis.read(cx).url.clone(),
            EndpointFocusTarget::Rest => self.rest.url_input.clone(),
            EndpointFocusTarget::Graphql => self.graphql.url_input.clone(),
            EndpointFocusTarget::WebSocket => self.realtime.websocket_url_input.clone(),
            EndpointFocusTarget::Sse => self.realtime.sse_url_input.clone(),
            EndpointFocusTarget::SocketIo => self.realtime.socketio_url_input.clone(),
            EndpointFocusTarget::Socket(udp) => self.socket_state(udp).address.clone(),
            EndpointFocusTarget::Mqtt => self.realtime.mqtt_url_input.clone(),
            EndpointFocusTarget::Industrial => self.industrial.host_input.clone(),
            EndpointFocusTarget::None => {
                self.set_local_toast_message("Settings has no network endpoint", cx);
                return;
            }
        };
        input.update(cx, |state, cx| state.focus(window, cx));
    }

    pub(super) fn execute_send_shortcut(&mut self, cx: &mut Context<Self>) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.active_module == AppModule::Rest && self.runner.as_ref().is_some_and(|r| r.active) {
            self.set_local_toast_message("Use Run saved or Run collection to review Runner inputs; the hidden request was not sent", cx);
            return;
        }
        if self.active_module == AppModule::Grpc {
            self.grpc.update(cx, |view, cx| view.call(cx));
            return;
        }
        let target = send_shortcut_target(
            self.active_module,
            self.realtime.mode,
            self.active_request().ws_is_connected,
            self.realtime.socketio.connection_state,
            self.realtime.mqtt.connection_state,
        );
        match target {
            SendShortcutTarget::Serial => self.serial.update(cx, |view,cx| view.send(cx)),
            SendShortcutTarget::Coap => self.coap.update(cx, |view,cx| view.send(cx)),
            SendShortcutTarget::Nats => self.nats.update(cx, |view,cx| view.send(rustman_application::nats::SendKind::Publish, cx)),
            SendShortcutTarget::Redis => self.redis.update(cx, |view,cx| view.execute(false, cx)),
            SendShortcutTarget::Rest => self.send_active_rest_request(cx),
            SendShortcutTarget::Graphql => self.run_graphql_operation(cx),
            SendShortcutTarget::WebSocketConnect => self.toggle_active_websocket_connection(cx),
            SendShortcutTarget::WebSocketMessage => self.send_websocket_message(cx),
            SendShortcutTarget::SseToggle => self.toggle_sse_connected(cx),
            SendShortcutTarget::SocketIoConnect => self.toggle_socketio_connected(cx),
            SendShortcutTarget::SocketIoEmit => self.emit_socketio_message(cx),
            SendShortcutTarget::MqttConnect => self.toggle_mqtt_connected(cx),
            SendShortcutTarget::Socket(udp) => self.send_socket(udp, cx),
            SendShortcutTarget::MqttPublish => self.publish_mqtt_message(cx),
            SendShortcutTarget::IndustrialOperation => self.execute_visible_industrial_shortcut(cx),
            SendShortcutTarget::None => {
                self.set_local_toast_message("No network action is available in Settings", cx)
            }
        }
    }

    fn execute_visible_industrial_shortcut(&mut self, cx: &mut Context<Self>) {
        let mode = self.industrial.mode;
        let point_surface = if mode == IndustrialMode::OpcUa {
            self.industrial.monitor_visible
        } else {
            self.industrial.points_visible
        };
        if point_surface || matches!(mode, IndustrialMode::Bacnet | IndustrialMode::Iec104 | IndustrialMode::Dlt645 | IndustrialMode::Snmp) {
            self.set_local_toast_message("Use the visible Read, Subscribe or explicit write action; Send does not operate hidden forms", cx);
            return;
        }
        match mode {
            IndustrialMode::Modbus => self.execute_industrial_operation(cx),
            IndustrialMode::OpcUa => self.execute_opcua_operation(cx),
            IndustrialMode::EthernetIp => self.execute_ethernet_ip_operation(cx),
            IndustrialMode::SiemensS7 => self.execute_siemens_s7_operation(cx),
            IndustrialMode::OmronFins => self.execute_omron_fins_operation(cx),
            IndustrialMode::MitsubishiMc => self.execute_mitsubishi_mc_operation(cx),
            _ => {}
        }
    }
}
