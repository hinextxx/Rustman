use super::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Disableable, StyledExt};

fn sse_connection_button_label(state: ConnectionState) -> &'static str {
    protocol_connection_button_label(state, "Start", "Stop", "Stopping")
}

impl RustmanAppView {
    pub(super) fn render_realtime_sse(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_h_0()
            .bg(cx.theme().background)
            .child(self.render_realtime_sse_header(window, cx))
            .child(self.render_sse_status_bar(cx))
            .child(self.render_sse_log_panel(window, cx))
    }

    fn render_realtime_sse_header(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let state = self.realtime.sse.connection_state;
        let is_active = state != ConnectionState::Disconnected;

        ui_layout::connection_row()
            .p(PANEL_PADDING)
            .bg(cx.theme().secondary)
            .rounded(cx.theme().radius)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(connection_field("URL", ConnectionWidth::text("localhost:8080/events", 560.).accessory(),
                Input::new(&self.realtime.sse_url_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(is_active), window, cx))
            .child(connection_field("Event type", ConnectionWidth::text("message", 180.).accessory(),
                Input::new(&self.realtime.sse_event_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(is_active), window, cx))
            .child(self.endpoint_variables_button(variable_authoring::Endpoint::Realtime(RealtimeMode::Sse), cx))
            .child(self.render_native_realtime_request_actions(RealtimeMode::Sse, cx))
            .child(Button::new("sse-security").ghost().label(tr("Security"))
                .tooltip(tr("Session authentication and resource TLS / proxy"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.ensure_native_realtime_request(RealtimeMode::Sse, cx);
                    this.queue_native_realtime_update(RealtimeMode::Sse, cx);
                    this.open_network_security(this.native_realtime_request_id(RealtimeMode::Sse).map(str::to_owned), window, cx);
                })))
            .child(
                Button::new("sse-options")
                    .ghost()
                    .icon(IconName::Settings)
                    .tooltip(tr("Headers and authorization"))
                    .disabled(is_active)
                    .on_click(cx.listener(|this, _, window, cx| this.edit_sse_options(window, cx))),
            )
            .child(
                Button::new("sse-save")
                    .with_size(FORM_CONTROL_SIZE)
                    .ghost()
                    .icon(Icon::new(IconName::File).size(px(14.)))
                    .label(tr("Save"))
                    .tooltip(tr("Save the SSE request"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_native_realtime_request(RealtimeMode::Sse, cx);
                    })),
            )

            .child(
                ui_layout::stateful_action(("sse-start", protocol_connection_button_state_key(state)), ["Start", "Stop", "Stopping", "Cancel"], window, cx)
                    .disabled(state == ConnectionState::Disconnecting)
                    .with_variant(if state == ConnectionState::Disconnected {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    })
                    .label(sse_connection_button_label(state))
                    .tooltip(match state {
                        ConnectionState::Disconnected => "Start the SSE stream",
                        ConnectionState::Disconnecting => "Waiting for the SSE stream to stop",
                        _ => "Stop the SSE stream",
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_sse_connected(cx);
                    })),
            )
    }

    fn render_sse_status_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = self.realtime.sse.connection_state;
        ui_layout::status_strip(cx)
            .child(
                div()
                    .size(px(7.))
                    .rounded_full()
                    .bg(if state == ConnectionState::Connected {
                        cx.theme().green
                    } else {
                        cx.theme().muted_foreground
                    }),
            )
            .child(div().text_xs().font_medium().child(format!("{state:?}")))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("Server-Sent Events stream")),
            )
    }

    fn render_sse_log_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.render_section_header(
                cx,
                "SSE Log",
                self.render_realtime_log_controls(cx, RealtimeLogKind::Sse),
            ))
            .child(
                self.render_virtual_log(
                    crate::gui::views::app_view::realtime::logs::TrafficScope::Sse,
                    self.realtime
                        .sse
                        .logs
                        .iter()
                        .enumerate()
                        .map(|(index, entry)| (RealtimeLogTarget::Sse(index), entry.expanded))
                        .collect(),
                    &self.realtime.sse.log_scroll,
                    (
                        "No SSE events yet",
                        "Start a stream to inspect incoming events.",
                    ),
                    cx,
                ),
            )
    }
}
