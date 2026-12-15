use gpui_kit::component::input::Editor;
use super::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::input::Input;
use gpui_kit::component::select::Select;
use gpui_kit::component::{Disableable, StyledExt};

fn socketio_connection_button_label(state: ConnectionState) -> &'static str {
    protocol_connection_button_label(state, "Connect", "Disconnect", "Disconnecting")
}

fn socketio_can_emit(state: ConnectionState, event: &str, message: &str) -> bool {
    state == ConnectionState::Connected
        && !event.trim().is_empty()
        && !message.trim().is_empty()
}

fn socketio_auth_toggle_state(
    auth_type: &str,
    auth_enabled: bool,
    connection_active: bool,
) -> (bool, bool) {
    let has_auth = auth_type != "None";
    (has_auth && auth_enabled, connection_active || !has_auth)
}

impl RustmanAppView {
    pub(super) fn render_realtime_socketio(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_realtime_socketio_header(window, cx))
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
                                self.workspace_tabs("socketio-tabs", self.realtime.tab as usize)
                                    .bg(cx.theme().tab_bar)
                                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                        this.set_realtime_tab(RealtimeTab::from_index(*ix), cx);
                                    }))
                                    .child(Tab::new().label(tr("Communication")))
                                    .child(Tab::new().label(tr("Authorization"))),
                            ),
                    )
                    .child(match self.realtime.tab {
                        RealtimeTab::Messages => self
                            .render_realtime_socketio_communication_tab(cx)
                            .into_any_element(),
                        RealtimeTab::History => self
                            .render_realtime_socketio_auth_tab(cx)
                            .into_any_element(),
                    }),
            )
            .child(self.render_socketio_log_panel(window, cx))
    }

    fn render_realtime_socketio_header(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let state = self.realtime.socketio.connection_state;
        let is_active = state != ConnectionState::Disconnected;

        ui_layout::connection_row()
            .p(PANEL_PADDING)
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(connection_field("URL (Socket.IO v4)", ConnectionWidth::text("localhost:8080", 520.).accessory(),
                Input::new(&self.realtime.socketio_url_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(is_active), window, cx))
            .child(connection_field("Path", ConnectionWidth::text("/socket.io", 180.).accessory(),
                Input::new(&self.realtime.socketio_path_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(is_active), window, cx))
            .child(self.endpoint_variables_button(variable_authoring::Endpoint::Realtime(RealtimeMode::SocketIo), cx))
            .child(Button::new("socketio-security").label(tr("Security")).with_size(FORM_CONTROL_SIZE)
                .on_click(cx.listener(|this, _, window, cx| this.open_network_security(this.realtime.store.drafts.socketio_request_id.clone(), window, cx))))
            .child(self.render_native_realtime_request_actions(RealtimeMode::SocketIo, cx))
            .child(
                Button::new("socketio-save")
                    .with_size(FORM_CONTROL_SIZE)
                    .ghost()
                    .icon(Icon::new(IconName::File).size(px(14.)))
                    .label(tr("Save"))
                    .tooltip(tr("Save the Socket.IO request"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_native_realtime_request(RealtimeMode::SocketIo, cx);
                    })),
            )

            .child(
                ui_layout::stateful_action((
                    "socketio-connect",
                    protocol_connection_button_state_key(state),
                ), ["Connect", "Disconnect", "Disconnecting", "Cancel"], window, cx)
                .disabled(state == ConnectionState::Disconnecting)
                .with_variant(if state == ConnectionState::Disconnected {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .label(socketio_connection_button_label(state))
                .tooltip(match state {
                    ConnectionState::Disconnected => "Connect to the Socket.IO server",
                    ConnectionState::Disconnecting => {
                        "Waiting for the Socket.IO connection to close"
                    }
                    _ => "Disconnect from the Socket.IO server",
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_socketio_connected(cx);
                })),
            )
    }

    fn render_realtime_socketio_communication_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = self.realtime.socketio.connection_state;
        let event = self.realtime.store.drafts.socketio_event.as_str();
        let message = self.realtime.store.drafts.socketio_message.as_str();
        let message_is_empty = self.realtime.store.drafts.socketio_message.is_empty();
        let attachments_empty = self.realtime.store.drafts.socketio_attachments.is_empty();
        let payload_status = super::payload_authoring::message_status(self.realtime.store.drafts.socketio_encoding, message);
        let can_emit = socketio_can_emit(state, event, message)
            || (state == ConnectionState::Connected && !event.trim().is_empty()
                && self.realtime.store.drafts.socketio_encoding == rustman_application::payloads::PayloadEncoding::Text);
        let content_type = self
            .realtime
            .socketio
            .message_type_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or("JSON");
        let is_json = content_type == "JSON";

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("Event")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.realtime.socketio_event_input)),
                    )
                    .child(
                        Checkbox::new("socketio-request-ack")
                            .label(tr("Request ack"))
                            .checked(self.realtime.store.drafts.socketio_request_ack)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.realtime.store.drafts.socketio_request_ack = *checked;
                                this.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                                this.schedule_gui_session_save(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        form_action("socketio-emit")
                            .with_variant(ButtonVariant::Primary)
                            .icon(Icon::new(IconName::ArrowRight).size(px(14.)))
                            .label(tr("Emit"))
                            .disabled(!can_emit)
                            .tooltip(match state {
                                ConnectionState::Connected if event.trim().is_empty() => {
                                    "Enter a Socket.IO event name"
                                }
                                ConnectionState::Connected if !can_emit => {
                                    "Enter a Socket.IO message"
                                }
                                ConnectionState::Connected => "Emit the Socket.IO event",
                                _ => "Connect to the Socket.IO server before emitting",
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.emit_socketio_message(cx);
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_section_header(
                        cx,
                        "Message",
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(payload_status))
                            .child(
                                Select::new(&self.realtime.socketio.message_type_select)
                                    .small()
                                    .w(px(105.)),
                            )
                            .child(
                                Checkbox::new("socketio-clear-on-send")
                                    .label(tr("Clear input"))
                                    .checked(self.realtime.socketio.clear_input_on_send)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.realtime.socketio.clear_input_on_send = *checked;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("socketio-message-docs")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                    .tooltip(tr("Open Realtime API documentation"))
                                    .on_click(|_, _, cx| {
                                        cx.open_url("https://docs.hoppscotch.io/documentation/features/realtime-api-testing");
                                    }),
                            )
                            .child(
                                Button::new("socketio-clear-message")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::Delete).size(px(14.)))
                                    .disabled(message_is_empty && attachments_empty)
                                    .tooltip(tr("Clear the Socket.IO message and all attachments"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_socketio_message(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("socketio-message-wrap")
                                    .xsmall()
                                    .ghost()
                                    .selected(self.realtime.socketio.message_soft_wrap)
                                    .icon(Icon::new(IconName::Maximize).size(px(14.)))
                                    .tooltip(tr("Toggle Socket.IO message line wrap"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_socketio_message_soft_wrap(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("socketio-message-prettify")
                                    .xsmall()
                                    .ghost()
                                    .disabled(message_is_empty || !is_json)
                                    .icon(Icon::new(IconName::Replace).size(px(14.)))
                                    .tooltip(if is_json {
                                        "Format the Socket.IO message as JSON"
                                    } else {
                                        "JSON formatting requires JSON content"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.prettify_socketio_message(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("socketio-message-import")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::File).size(px(14.)))
                                    .tooltip("Load a UTF-8 message (256 KiB maximum); use Attach file for binary data")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prompt_for_socketio_message_file(cx);
                                    })),
                            ),
                    ))
                    .child(self.render_socketio_attachments(cx))
                    .child(
                        v_flex().flex_1().min_h_0().p(PANEL_PADDING).child(
                            Editor::new(&self.realtime.socketio_message_input).h_full(),
                        ),
                    ),
            )
    }

    fn render_realtime_socketio_auth_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let is_active = self.realtime.socketio.connection_state != ConnectionState::Disconnected;
        let auth_enabled = self.realtime.store.drafts.socketio_auth_enabled;
        let auth_type = self.realtime.store.drafts.socketio_auth_type.as_str();
        let (auth_checked, auth_toggle_disabled) =
            socketio_auth_toggle_state(auth_type, auth_enabled, is_active);

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                    .child(tr("Authorization Type")),
                            )
                            .child(
                                Select::new(&self.realtime.socketio_auth_type_select)
                                    .disabled(is_active),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Checkbox::new("socketio-auth-enabled")
                                    .label(tr("Enabled"))
                                    .checked(auth_checked)
                                    .disabled(auth_toggle_disabled)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.realtime.store.drafts.socketio_auth_enabled = *checked;
                                        this.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                                        this.schedule_gui_session_save(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("socketio-auth-docs")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                    .tooltip(tr("Open Socket.IO authorization documentation"))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.open_url("https://docs.hoppscotch.io/documentation/features/realtime-api-testing/socket-io");
                                    })),
                            )
                            .child(
                                Button::new("socketio-auth-clear")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::Delete).size(px(14.)))
                                    .disabled(
                                        is_active
                                            || auth_type == "None"
                                            || self
                                                .realtime
                                                .store
                                                .drafts
                                                .socketio_auth_token
                                                .is_empty(),
                                    )
                                    .tooltip(if is_active {
                                        "Disconnect before clearing authorization"
                                    } else {
                                        "Clear Socket.IO authorization"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_socketio_auth(window, cx);
                                    })),
                            ),
                    ),
            )
            .when(auth_type == "None", |this| {
                this.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(WORKSPACE_GAP)
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(IconName::Info).size(px(28.)))
                        .child(
                            div()
                                .text_sm()
                                .font_medium()
                                .child(tr("This connection is not authorized")),
                        )
                        .child(
                            Button::new("socketio-auth-empty-docs")
                                .small()
                                .outline()
                                .label(tr("Documentation"))
                                .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.open_url("https://docs.hoppscotch.io/documentation/features/authorization");
                                })),
                        ),
                )
            })
            .when(auth_type == "Bearer Token", |this| this.child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .px_3()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr("Token")),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_h_0()
                                    .gap(WORKSPACE_GAP)
                                    .overflow_y_scrollbar()
                                    .px_3()
                                    .py_2()
                                    .child(
                                        Input::new(
                                            &self.realtime.socketio_auth_token_input,
                                        )
                                        .cleanable(true)
                                        .mask_toggle()
                                        .w_full()
                                        .disabled(is_active),
                                    )
                                    .child(credential_policy::saved_literal_hint()),
                            ),
                    )
                    .child(
                        div()
                            .w_1_3()
                            .h_full()
                            .child(self.render_fill_box(
                                cx,
                                "Authorization helper",
                                DescriptionList::new()
                                    .columns(1)
                                    .label_width(px(96.))
                                    .bordered(false)
                                    .item("Bearer", "Sent as Socket.IO auth.token.", 1),
                            )),
                    ),
            ))
    }

    fn render_socketio_log_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .h(px(230.))
            .min_h(px(150.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(self.render_section_header(
                cx,
                "Socket.IO Log",
                self.render_realtime_log_controls(cx, RealtimeLogKind::SocketIo),
            ))
            .child(self.render_virtual_log(
                crate::gui::views::app_view::realtime::logs::TrafficScope::SocketIo,
                self.realtime.socketio.logs.iter().enumerate().map(|(index, entry)| (RealtimeLogTarget::SocketIo(index), entry.expanded)).collect(),
                &self.realtime.socketio.log_scroll,
                ("No Socket.IO events yet", "Connect and emit an event to inspect traffic."),
                cx,
            ))
    }
}
