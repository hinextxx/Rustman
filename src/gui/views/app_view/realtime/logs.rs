use super::*;
use crate::gui::traffic::{export_snapshot, TrafficRow};
use gpui_kit::component::{v_virtual_list, VirtualListScrollHandle};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(in crate::gui::views::app_view) enum TrafficScope {
    Graphql,
    WebSocket,
    Sse,
    SocketIo,
    Mqtt,
    Tcp,
    Udp,
}
impl TrafficScope {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Graphql => "graphql-subscription-log-scroll",
            Self::WebSocket => "websocket-log-scroll",
            Self::Sse => "sse-log-scroll",
            Self::SocketIo => "socketio-log-scroll",
            Self::Mqtt => "mqtt-log-scroll",
            Self::Tcp => "tcp-traffic",
            Self::Udp => "udp-traffic",
        }
    }
    fn events(self) -> bool {
        matches!(
            self,
            Self::Graphql | Self::Sse | Self::SocketIo | Self::Mqtt
        )
    }
}

pub(super) fn realtime_log_row_height(expanded: bool) -> Pixels {
    px(if expanded { 256. } else { 64. })
}

pub(super) fn realtime_log_preview(message: &str) -> String {
    let mut preview = String::new();
    for (index, character) in message.chars().enumerate() {
        if index == 512 || (character == '\n' && preview.contains('\n')) {
            preview.push_str("...");
            break;
        }
        preview.push(character);
    }
    preview
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn render_virtual_log(
        &self,
        scope: TrafficScope,
        targets: Vec<(RealtimeLogTarget, bool)>,
        scroll: &ScrollHandle,
        empty: (&str, &str),
        cx: &Context<Self>,
    ) -> AnyElement {
        let handle = VirtualListScrollHandle::from(scroll.clone());
        self.render_virtual_log_with_handle(scope, targets, &handle, empty, cx)
    }

    pub(in crate::gui::views::app_view) fn render_virtual_log_with_handle(
        &self,
        scope: TrafficScope,
        targets: Vec<(RealtimeLogTarget, bool)>,
        handle: &VirtualListScrollHandle,
        empty: (&str, &str),
        cx: &Context<Self>,
    ) -> AnyElement {
        let total = targets.len();
        let filter = &self.realtime.traffic_filters[scope as usize];
        let query = filter.query(cx);
        let targets: Vec<_> = targets
            .into_iter()
            .filter(|(target, _)| {
                query.as_ref().is_ok_and(|query| {
                    self.traffic_row(*target)
                        .is_some_and(|row| query.matches(&row))
                })
            })
            .collect();
        let toolbar = filter.toolbar(
            (targets.len(), total),
            scope.events(),
            cx,
            move |this, _, _, cx| this.export_traffic(scope, cx),
            Some(Box::new(move |this, _, _, cx| this.inspect_frozen_traffic(scope, cx))),
        );
        if targets.is_empty() {
            let empty = if total > 0 {
                (
                    "No matching traffic",
                    "Change the filters to inspect retained entries.",
                )
            } else {
                empty
            };
            return v_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .child(toolbar)
                .child(self.render_empty_state(cx, empty.0, empty.1))
                .into_any_element();
        }
        let sizes = Rc::new(
            targets
                .iter()
                .map(|(_, expanded)| gpui_kit::size(px(0.), realtime_log_row_height(*expanded)))
                .collect(),
        );
        v_flex()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(toolbar)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_virtual_list(
                            cx.entity(),
                            scope.id(),
                            sizes,
                            move |this, range, window, cx| {
                                range
                                    .map(|index| {
                                        this.render_virtual_log_target(targets[index].0, window, cx)
                                    })
                                    .collect()
                            },
                        )
                        .track_scroll(handle),
                    )
                    .vertical_scrollbar(handle),
            )
            .into_any_element()
    }

    pub(super) fn traffic_row(&self, target: RealtimeLogTarget) -> Option<TrafficRow<'_>> {
        if let RealtimeLogTarget::WebSocket(index) = target {
            let entry = self.active_request().ws_messages.get(index)?;
            return Some(TrafficRow {
                mqtt_metadata: None,
                time: &entry.timestamp,
                source: &entry.sender,
                destination: None,
                message: &entry.content,
                bytes: entry.bytes.as_deref(),
                semantics: match entry.frame_type.as_str() { "text" => "websocket-text-frame", "binary" => "websocket-binary-frame", _ => "websocket-control-frame" },
            });
        }
        let (entry, bytes, semantics) = match target {
            RealtimeLogTarget::Socket(udp, index) => {
                let entry = (if udp {
                    &self.realtime.udp
                } else {
                    &self.realtime.tcp
                })
                .logs
                .get(index)?;
                (
                    &entry.view,
                    entry.bytes.as_deref(),
                    if udp {
                        "udp-datagram"
                    } else {
                        "tcp-stream-fragment"
                    },
                )
            }
            RealtimeLogTarget::Graphql(index) => (
                self.graphql.subscription_logs.get(index)?,
                None,
                "graphql-event",
            ),
            RealtimeLogTarget::Sse(index) => {
                (self.realtime.sse.logs.get(index)?, None, "sse-event")
            }
            RealtimeLogTarget::SocketIo(index) => (
                &self.realtime.socketio.logs.get(index)?.view,
                self.realtime.socketio.logs.get(index)?.bytes.as_deref(),
                self.realtime.socketio.logs.get(index)?.semantics,
            ),
            RealtimeLogTarget::Mqtt(index) => {
                let entry = self.realtime.mqtt.logs.get(index)?;
                (&entry.view, entry.bytes.as_deref(), entry.semantics)
            }
            RealtimeLogTarget::WebSocket(_) => unreachable!(),
        };
        Some(TrafficRow {
            mqtt_metadata: match target {
                RealtimeLogTarget::Mqtt(index) => self.realtime.mqtt.logs.get(index)?.mqtt_metadata,
                _ => None,
            },
            time: &entry.time,
            source: &entry.source,
            destination: entry.destination.as_deref(),
            message: &entry.message,
            bytes,
            semantics,
        })
    }

    pub(super) fn filtered_traffic_rows(&self, scope: TrafficScope, cx: &Context<Self>) -> Result<Vec<TrafficRow<'_>>, String> {
        let query = self.realtime.traffic_filters[scope as usize].query(cx)?;
        // Resolve indices at click time, before any picker can outlive retention/eviction.
        let (len, target): (usize, fn(usize) -> RealtimeLogTarget) = match scope {
            TrafficScope::WebSocket => (
                self.active_request().ws_messages.len(),
                RealtimeLogTarget::WebSocket,
            ),
            TrafficScope::Graphql => (
                self.graphql.subscription_logs.len(),
                RealtimeLogTarget::Graphql,
            ),
            TrafficScope::Sse => (self.realtime.sse.logs.len(), RealtimeLogTarget::Sse),
            TrafficScope::SocketIo => (
                self.realtime.socketio.logs.len(),
                RealtimeLogTarget::SocketIo,
            ),
            TrafficScope::Mqtt => (self.realtime.mqtt.logs.len(), RealtimeLogTarget::Mqtt),
            TrafficScope::Tcp => (self.realtime.tcp.logs.len(), |i| {
                RealtimeLogTarget::Socket(false, i)
            }),
            TrafficScope::Udp => (self.realtime.udp.logs.len(), |i| {
                RealtimeLogTarget::Socket(true, i)
            }),
        };
        let topic = self
            .realtime
            .store
            .drafts
            .mqtt_log_tabs
            .get(self.realtime.store.drafts.mqtt_active_log)
            .map(|topic| self.resolve_environment_template(topic))
            .unwrap_or_else(|| crate::gui::realtime::MQTT_ALL_TOPICS_TAB.into());
        let rows = (0..len)
            .filter_map(|index| self.traffic_row(target(index)))
            .filter(|row| {
                query.matches(row)
                    && (!matches!(scope, TrafficScope::Mqtt)
                        || crate::gui::realtime::mqtt_log_tab_matches_destination(
                            &topic,
                            row.destination,
                        ))
            }).collect();
        Ok(rows)
    }

    fn export_traffic(&mut self, scope: TrafficScope, cx: &mut Context<Self>) {
        let result = self.filtered_traffic_rows(scope, cx).and_then(|rows| export_snapshot(scope.id(), rows));
        match result {
            Ok(bytes) => self.prompt_write_bytes_file(
                bytes,
                format!(
                    "{}-{}.json",
                    scope.id(),
                    chrono::Local::now().format("%Y%m%d-%H%M%S")
                ),
                "Export",
                "Filtered traffic",
                cx,
            ),
            Err(error) => self.set_local_toast_message(error, cx),
        }
    }

    fn render_virtual_log_target(
        &self,
        target: RealtimeLogTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let RealtimeLogTarget::Socket(udp, index) = target {
            return self.render_socket_log_entry(udp, index, window, cx);
        }
        if let RealtimeLogTarget::WebSocket(index) = target {
            let request = self.active_request();
            let Some(message) = request.ws_messages.get(index) else {
                return div().into_any_element();
            };
            return self
                .render_log_row(
                    window,
                    cx,
                    RealtimeLogRow {
                        id: format!("websocket-log-{index}"),
                        time: &message.timestamp,
                        message: &format!(
                            "[{}; {} bytes] {}",
                            message.frame_type, message.payload_size, message.content
                        ),
                        source: &message.sender,
                        payload: &message.content,
                        original_bytes: message.bytes.clone(),
                        file_slug: "websocket",
                        subject: "WebSocket log entry",
                        target,
                        expanded: self.realtime.websocket_expanded_log_index == Some(index),
                    },
                )
                .into_any_element();
        }
        let (entry, index, slug, subject) = match target {
            RealtimeLogTarget::Graphql(index) => (
                self.graphql.subscription_logs.get(index),
                index,
                "graphql-subscription",
                "GraphQL subscription log entry",
            ),
            RealtimeLogTarget::Sse(index) => (
                self.realtime.sse.logs.get(index),
                index,
                "sse",
                "SSE log entry",
            ),
            RealtimeLogTarget::SocketIo(index) => (
                self.realtime.socketio.logs.get(index).map(|entry| &entry.view),
                index,
                "socketio",
                "Socket.IO log entry",
            ),
            RealtimeLogTarget::Mqtt(index) => (
                self.realtime.mqtt.logs.get(index).map(|entry| &entry.view),
                index,
                "mqtt",
                "MQTT log entry",
            ),
            RealtimeLogTarget::WebSocket(_) | RealtimeLogTarget::Socket(_, _) => unreachable!(),
        };
        let Some(entry) = entry else {
            return div().into_any_element();
        };
        let retained = match target {
            RealtimeLogTarget::SocketIo(index) => self.realtime.socketio.logs.get(index).map(|entry| (entry, TrafficScope::SocketIo)),
            RealtimeLogTarget::Mqtt(index) => self.realtime.mqtt.logs.get(index).map(|entry| (entry, TrafficScope::Mqtt)),
            _ => None,
        };
        let original_bytes = retained.and_then(|(entry, _)| entry.bytes.clone());
        let payload = retained.and_then(|(entry, scope)| entry.bytes.as_ref().map(|bytes| {
            use rustman_application::sockets::{SocketEncoding, SocketEncodingExt};
            let visible = &bytes[..bytes.len().min(16 * 1024)];
            let mut value = if self.realtime.traffic_filters[scope as usize].hex_display(cx) {
                SocketEncoding::Hex.display(visible)
            } else {
                String::from_utf8_lossy(visible).into_owned()
            };
            if visible.len() != bytes.len() { value.push_str("\n[Preview limited; download retains the complete payload]"); }
            value
        })).unwrap_or_else(|| entry.message.clone());
        let message = if let Some((retained, _)) = retained.filter(|(entry, _)| entry.bytes.is_some()) {
            let metadata = retained.mqtt_metadata.map(|meta| format!("QoS {} | Retain {} | DUP {} | ", rustman_application::mqtt::qos_number(meta.qos), meta.retain, meta.dup)).unwrap_or_default();
            format!("{metadata}[{}; {} bytes] {}", retained.semantics, retained.bytes.as_ref().map_or(0, |bytes| bytes.len()), realtime_log_preview(&payload))
        } else {
            let semantics = self.traffic_row(target).map_or("retained-event", |row| row.semantics);
            let destination = entry.destination.as_deref().map(|value| format!(" / {value}")).unwrap_or_default();
            format!("[{semantics}{destination}; {} retained UTF-8 bytes] {}", entry.message.len(), realtime_log_preview(&entry.message))
        };
        let source = &entry.source;
        self.render_log_row(
            window,
            cx,
            RealtimeLogRow {
                id: format!("{slug}-log-{index}"),
                time: &entry.time,
                message: &message,
                source,
                payload: &payload,
                original_bytes,
                file_slug: slug,
                subject,
                target,
                expanded: entry.expanded,
            },
        )
        .into_any_element()
    }
}
