use gpui_kit::component::input::Editor;
use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn render_socket_workspace(
        &self,
        udp: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let socket = self.socket_state(udp);
        let active = socket.state != ConnectionState::Disconnected;
        let pending = socket.pending.is_some();
        let protocol = if udp { "UDP" } else { "TCP" };
        let controls = h_flex()
            .gap_2()
            .items_center()
            .child(
                Button::new(("socket-follow", usize::from(udp)))
                    .ghost()
                    .with_size(FORM_CONTROL_SIZE)
                    .selected(socket.follow)
                    .label(tr("Follow"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let socket = this.socket_state_mut(udp);
                        socket.follow = !socket.follow;
                        if socket.follow {
                            socket.scroll.scroll_to_bottom();
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new(("socket-clear", usize::from(udp)))
                    .ghost()
                    .with_size(FORM_CONTROL_SIZE)
                    .label(tr("Clear"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let socket = this.socket_state_mut(udp);
                        socket.logs.clear();
                        socket.tx = 0;
                        socket.rx = 0;
                        cx.notify();
                    })),
            );
        let endpoint = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap_2()
            .p(PANEL_PADDING)
            .items_center()
            .flex_shrink_0()
            .bg(cx.theme().secondary)
            .rounded_t(cx.theme().radius)
            .when(!udp, |row| row.rounded_b(cx.theme().radius))
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(210.))
                    .min_w(px(210.))
                    .child(common::realtime_connection_input(
                        &socket.address,
                        Some("Remote"),
                        active && !udp,
                        cx,
                    )),
            )
            .child(
                div().w(px(160.)).min_w(px(136.)).flex_shrink(1.)
                    .child(common::realtime_connection_input(
                        &socket.timeout, Some("Timeout ms"), active, cx,
                    )),
            )
            .child(self.endpoint_variables_button(variable_authoring::Endpoint::Realtime(
                if udp { RealtimeMode::Udp } else { RealtimeMode::Tcp }), cx))
            .when(!udp, |row| row.child(Button::new("tcp-tls").label("TLS").with_size(FORM_CONTROL_SIZE)
                .disabled(active || socket.request_id.is_none()).tooltip("Use tcps://host:port for TLS; configure exact-scope CA/client profiles in Settings")
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(id) = this.realtime.tcp.request_id.clone() { this.select_tls_for_request(id, window, cx); }
                }))))
            .child(
                Button::new(("socket-save", usize::from(udp)))
                    .ghost()
                    .with_size(FORM_CONTROL_SIZE)
                    .label(tr("Save"))
                    .icon(IconName::File)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.save_native_realtime_request(
                            if udp {
                                RealtimeMode::Udp
                            } else {
                                RealtimeMode::Tcp
                            },
                            cx,
                        )
                    })),
            )
            .child(
                ui_layout::stateful_action(("socket-toggle", usize::from(udp)), ["Connect", "Disconnect", "Start listening", "Stop listening", "Stopping...", "Cancel"], window, cx)
                    .primary()
                    .disabled(
                        socket.state == ConnectionState::Disconnecting || socket.creating.is_some(),
                    )
                    .label(tr(socket_button_label(udp, socket.state)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_socket(udp, cx))),
            );
        let connection_options = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .px_3()
            .pb_2()
            .flex_shrink_0()
            .bg(cx.theme().secondary)
            .rounded_b(cx.theme().radius)
            .when(udp, |this| {
                this.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(common::realtime_connection_input(
                            &socket.bind,
                            Some("Local bind"),
                            active,
                            cx,
                        )),
                )
            });
        let payload_input = socket.payload.read(cx).value();
        let payload_status = if endpoint_contains_template(&payload_input) {
            "Templated payload; validated after resolution".into()
        } else {
            super::super::payload_authoring::socket_message_status(socket.encoding(cx), &payload_input,
                if udp { rustman_application::protocol::MAX_UDP_DATAGRAM_BYTES }
                    else { rustman_application::protocol::MAX_TCP_SEND_BYTES }, true)
        };
        let payload_controls = h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap(ui_layout::CONTROL_GAP)
            .px(PANEL_PADDING)
            .py(LABEL_GAP)
            .when(!udp, |view| view.child(form_action("tcp-stream-tools")
                .label(tr("Stream"))
                .tooltip(socket.stream_tools.read(cx).label())
                .on_click({
                let tools = socket.stream_tools.clone();
                move |_, window, cx| crate::gui::views::app_view::stream_tools::open(tools.clone(), window, cx)
            })))
            .child(
                Button::new(("socket-variables", usize::from(udp)))
                    .ghost()
                    .with_size(FORM_CONTROL_SIZE)
                    .label(tr("Variables"))
                    .disabled(socket.request_id.is_none() || socket.creating.is_some())
                    .tooltip("Edit request variables; they override the selected environment")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_socket_variables(udp, window, cx)
                    })),
            )
            .child(
                ui_layout::fixed_form_control(px(120.)).child(
                    Select::new(&socket.encoding).with_size(FORM_CONTROL_SIZE),
                ),
            )
            .child(
                ui_layout::stateful_action(("socket-send", usize::from(udp)), ["Send", "Cancel send"], window, cx)
                    .primary()
                    .label(if pending { tr("Cancel send") } else { tr("Send") })
                    .disabled(socket.state != ConnectionState::Connected)
                    .on_click(cx.listener(move |this, _, _, cx| this.send_socket(udp, cx))),
            );
        let editor = v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(self.render_section_header(cx, "Payload", div().text_xs().child(payload_status)))
            .child(payload_controls)
            .child(
                v_flex().flex_1().min_h_0().p(PANEL_PADDING).child(
                    self.render_editor_box(
                        cx,
                        "",
                        Editor::new(&socket.payload)
                            .h_full()
                            .w_full()
                            .disabled(socket.creating.is_some()),
                    ),
                ),
            );
        let status = ui_layout::status_strip(cx)
            .child(
                div()
                    .text_xs()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(socket.status.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .child(format!("TX {} B / RX {} B", socket.tx, socket.rx)),
            );
        let empty_help = if udp {
            "Start listening, then send a datagram. No remote handshake is performed."
        } else {
            "Connect to a TCP endpoint and send text or hexadecimal bytes."
        };
        let logs = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(self.render_section_header(cx, &format!("{protocol} traffic"), controls))
            .child(
                self.render_virtual_log_with_handle(
                    if udp { super::super::logs::TrafficScope::Udp } else { super::super::logs::TrafficScope::Tcp },
                    socket
                        .logs
                        .iter()
                        .enumerate()
                        .map(|(index, row)| {
                            (RealtimeLogTarget::Socket(udp, index), row.view.expanded)
                        })
                        .collect(),
                    &socket.scroll,
                    ("No socket traffic", empty_help),
                    cx,
                ),
            );
        v_flex()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(self.render_socket_request_tabs(udp, cx))
            .child(endpoint)
            .when(udp, |view| view.child(connection_options))
            .child(editor)
            .child(status)
            .child(logs)
            .into_any_element()
    }

    pub(in crate::gui::views::app_view) fn render_socket_log_entry(
        &self,
        udp: bool,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let socket = self.socket_state(udp);
        let Some(entry) = socket.logs.get(index) else {
            return div().into_any_element();
        };
        let payload = entry
            .bytes
            .as_ref()
            .map(|bytes| socket.encoding(cx).display(bytes))
            .unwrap_or_else(|| entry.view.message.clone());
        let message = if entry.bytes.is_some() {
            format!("{}\n{payload}", entry.view.message)
        } else {
            payload.clone()
        };
        let row = self.render_log_row(
            window,
            cx,
            RealtimeLogRow {
                id: format!("socket-{udp}-{index}"),
                time: &entry.view.time,
                message: &message,
                source: &entry.view.source,
                payload: &payload,
                original_bytes: entry.bytes.clone().map(Into::into),
                file_slug: if udp { "udp" } else { "tcp" },
                subject: "Socket traffic",
                target: RealtimeLogTarget::Socket(udp, index),
                expanded: entry.view.expanded,
            },
        );
        row.into_any_element()
    }
}
