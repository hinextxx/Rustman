pub(super) mod workspace;

use super::*;

mod common;
pub(super) mod draft_sync;
pub(super) mod logs;
mod frozen;
mod reuse;
pub(super) mod payload_log;
pub(super) mod request_tabs;
mod mqtt;
mod mqtt_topics;
mod mqtt_lifecycle;
mod socketio;
pub(super) mod payload_authoring;
pub(super) mod sockets;
mod sse;
mod sse_options;
mod websocket;
mod websocket_authoring;
mod payload_file;

pub(in crate::gui::views::app_view) use common::RealtimeLogRow;

impl RustmanAppView {
    pub(super) fn render_realtime_module(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().background)
            .child(self.render_app_header(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p(PANEL_PADDING)
                    .gap(WORKSPACE_GAP)
                    .child(
                        div()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().tab_bar)
                            .child(
                                self.workspace_tabs("realtime-mode-tabs", self.realtime.mode as usize)
                                    .bg(cx.theme().tab_bar)
                                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                        this.set_realtime_mode(RealtimeMode::from_index(*ix), cx);
                                    }))
                                    .child(Tab::new().label("WebSocket"))
                                    .child(Tab::new().label("SSE"))
                                    .child(Tab::new().label("Socket.IO"))
                                    .child(Tab::new().label("MQTT"))
                                    .child(Tab::new().label("TCP"))
                                    .child(Tab::new().label("UDP"))
                                    .child(Tab::new().label("CoAP"))
                                    .child(Tab::new().label(tr("Serial")))
                                    .child(Tab::new().label("NATS"))
                                    .child(Tab::new().label("Redis")),
                            ),
                    )
                    .when(!matches!(self.realtime.mode, RealtimeMode::Tcp | RealtimeMode::Udp), |view| {
                        view.child(self.render_realtime_request_tabs(self.realtime.mode, cx))
                    })
                    .child(
                        common::realtime_workspace_viewport().child(match self.realtime.mode {
                            RealtimeMode::Nats => self.nats.clone().into_any_element(),
                            RealtimeMode::Redis => self.redis.clone().into_any_element(),
                            RealtimeMode::Serial => self.serial.clone().into_any_element(),
                            RealtimeMode::Coap => self.coap.clone().into_any_element(),
                            RealtimeMode::WebSocket => self
                                .render_realtime_websocket(window, cx)
                                .into_any_element(),
                            RealtimeMode::Sse => {
                                self.render_realtime_sse(window, cx).into_any_element()
                            }
                            RealtimeMode::SocketIo => {
                                self.render_realtime_socketio(window, cx).into_any_element()
                            }
                            RealtimeMode::Tcp => {
                                self.render_socket_workspace(false, window, cx).into_any_element()
                            }
                            RealtimeMode::Udp => {
                                self.render_socket_workspace(true, window, cx).into_any_element()
                            }
                            RealtimeMode::Mqtt => {
                                self.render_realtime_mqtt(window, cx).into_any_element()
                            }
                        }),
                    ),
            )
    }
}
