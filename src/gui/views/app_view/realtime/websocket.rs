use super::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::Disableable;

#[derive(Clone, Copy)]
struct WebSocketBackendState {
    label: &'static str,
    can_send: bool,
}

fn websocket_backend_state(method: &str) -> WebSocketBackendState {
    if method.eq_ignore_ascii_case("WS") {
        WebSocketBackendState {
            label: "Rustman WebSocket core",
            can_send: true,
        }
    } else {
        WebSocketBackendState {
            label: "Create or select a WS request to use the Rustman WebSocket core",
            can_send: false,
        }
    }
}

fn websocket_connection_action_key(
    backend_available: bool,
    is_pending: bool,
    is_connected: bool,
) -> usize {
    if !backend_available {
        0
    } else if is_pending {
        1
    } else if is_connected {
        2
    } else {
        3
    }
}

fn websocket_url_is_editable(
    backend_available: bool,
    is_pending: bool,
    is_connected: bool,
) -> bool {
    backend_available && !is_pending && !is_connected
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn save_active_websocket_request(&mut self, cx: &mut Context<Self>) {
        let request = self.active_request();
        if !websocket_backend_state(&request.method).can_send {
            self.set_local_error_message("Create or select a WebSocket request before saving", cx);
        } else if request.is_pending {
            self.set_local_toast_message("Wait for the WebSocket connection action to finish", cx);
        } else {
            if !self.flush_active_rest_request(cx) { return; }
            self.queue_gui_intent(GuiIntent::SaveRequest {
                request_id: self.rest.active_request_id.clone(),
            }, cx);
        }
    }

    pub(super) fn render_realtime_websocket(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_realtime_websocket_header(window, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(
                        div()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().tab_bar)
                            .child(
                                self.workspace_tabs("realtime-tabs", self.realtime.tab as usize)
                                    .bg(cx.theme().tab_bar)
                                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                        this.set_realtime_tab(RealtimeTab::from_index(*ix), cx);
                                    }))
                                    .child(Tab::new().label(tr("Communication")))
                                    .child(Tab::new().label(tr("Protocols"))),
                            ),
                    )
                    .child(match self.realtime.tab {
                        RealtimeTab::Messages => self.render_realtime_communication_tab(cx).into_any_element(),
                        RealtimeTab::History => self.render_realtime_protocols_tab(cx).into_any_element(),
                    }),
            )
            .child(self.render_realtime_log_panel_full(window, cx, "WebSocket Log"))
    }

    pub(super) fn render_realtime_websocket_header(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let active_request = self.active_request();
        let backend_state = websocket_backend_state(&active_request.method);
        let button_label = if active_request.is_pending {
            "Cancel"
        } else if active_request.ws_is_connected {
            "Disconnect"
        } else if !backend_state.can_send {
            "New WS"
        } else {
            "Connect"
        };
        let create_websocket_request = !backend_state.can_send;
        let url_is_editable = websocket_url_is_editable(
            backend_state.can_send,
            active_request.is_pending,
            active_request.ws_is_connected,
        );

        ui_layout::connection_row()
            .p(PANEL_PADDING)
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(connection_field("URL", ConnectionWidth::text("localhost:8080/ws", 700.).accessory(),
                        Input::new(&self.realtime.websocket_url_input)
                            .with_size(FORM_CONTROL_SIZE)
                            .w_full()
                            .disabled(!url_is_editable),
                window, cx))

            .child(self.endpoint_variables_button(variable_authoring::Endpoint::Realtime(RealtimeMode::WebSocket), cx))
            .child(Button::new("websocket-security").label(tr("Security")).with_size(FORM_CONTROL_SIZE)
                .disabled(create_websocket_request)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_network_security(Some(this.rest.active_request_id.clone()), window, cx);
                })))
            .child(
                ui_layout::stateful_action((
                    "connect",
                    websocket_connection_action_key(
                        backend_state.can_send,
                        active_request.is_pending,
                        active_request.ws_is_connected,
                    ),
                ), ["Connect", "Disconnect", "Cancel", "New WS"], window, cx)
                    .with_variant(if create_websocket_request {
                        ButtonVariant::Primary
                    } else if active_request.is_pending || active_request.ws_is_connected {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Primary
                    })
                    .label(tr(button_label))
                    .tooltip(if backend_state.can_send {
                        "Connect or disconnect the selected WebSocket request"
                    } else {
                        backend_state.label
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if create_websocket_request {
                            this.queue_gui_intent(GuiIntent::CreateWebSocketRequest, cx);
                        } else {
                            this.toggle_active_websocket_connection(cx);
                        }
                    })),
            )
            .child(
                Button::new("websocket-save")
                    .with_size(FORM_CONTROL_SIZE)
                    .ghost()
                    .icon(Icon::new(IconName::File).size(px(14.)))
                    .label(tr("Save"))
                    .disabled(create_websocket_request || active_request.is_pending)
                    .tooltip(tr("Save the selected WebSocket request"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_active_websocket_request(cx);
                    })),
            )
    }
}
