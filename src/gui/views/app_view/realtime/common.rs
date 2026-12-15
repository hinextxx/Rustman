use gpui_kit::component::input::Editor;
use super::*;
use std::{collections::hash_map::DefaultHasher, hash::{Hash, Hasher}, sync::Arc};
use crate::gui::views::app_view::response_presentation::bounded_text;

use gpui_kit::component::Disableable;
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::select::Select;
use gpui_kit::component::text::TextView;

pub(super) fn realtime_workspace_viewport() -> Div {
    // Each protocol owns its scroll regions; the workspace must not grow with their content.
    v_flex().flex_1().min_w_0().min_h_0().overflow_hidden()
}

pub(in crate::gui::views::app_view) fn realtime_connection_input(
    input: &Entity<InputState>,
    label: Option<&'static str>,
    disabled: bool,
    cx: &App,
) -> Input {
    Input::new(input)
        .with_size(FORM_CONTROL_SIZE)
        .w_full()
        .cleanable(true)
        .disabled(disabled)
        .when_some(label, |this, label| {
            this.prefix(
                Label::new(label)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .flex_shrink_0(),
            )
        })
}

struct LogPayloadPreview {
    markdown: String,
    limited: bool,
}

fn realtime_log_payload_preview(payload: &str) -> LogPayloadPreview {
    let raw = bounded_text(payload);
    let mut limited = raw.len() < payload.len();
    let (language, content) = if limited {
        ("text", raw.to_string())
    } else {
        match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(value) => (
                "json",
                serde_json::to_string_pretty(&value).unwrap_or_else(|_| raw.to_string()),
            ),
            Err(_) => ("text", raw.to_string()),
        }
    };
    let preview = bounded_text(&content);
    limited |= preview.len() < content.len();
    LogPayloadPreview {
        markdown: markdown_code_block(language, preview),
        limited,
    }
}

pub(in crate::gui::views::app_view) fn realtime_payload_view_id(row_id: &str, markdown: &str) -> ElementId {
    // Virtual rows reuse their indices after eviction. Changed previews must not
    // inherit TextView's old parsed content; unchanged ones retain their scroll.
    let mut hash = DefaultHasher::new();
    markdown.hash(&mut hash);
    ElementId::Name(format!("{row_id}-payload-{}", hash.finish()).into())
}

pub(in crate::gui::views::app_view) struct RealtimeLogRow<'a> {
    pub id: String,
    pub time: &'a str,
    pub message: &'a str,
    pub source: &'a str,
    pub payload: &'a str,
    pub original_bytes: Option<Arc<[u8]>>,
    pub file_slug: &'static str,
    pub subject: &'static str,
    pub target: RealtimeLogTarget,
    pub expanded: bool,
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn render_native_realtime_request_actions(
        &self,
        mode: RealtimeMode,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let request = self.native_realtime_request(mode);
        let notes_id = request.map(|request| request.id.clone());
        let request_name = request
            .map(|request| request.name.clone())
            .unwrap_or_else(|| "Unsaved request".to_string());
        let connection_state = match mode {
            RealtimeMode::Sse => self.realtime.sse.connection_state,
            RealtimeMode::SocketIo => self.realtime.socketio.connection_state,
            RealtimeMode::Mqtt => self.realtime.mqtt.connection_state,
            RealtimeMode::Tcp => self.realtime.tcp.state,
            RealtimeMode::Udp => self.realtime.udp.state,
            RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::WebSocket => ConnectionState::Disconnected,
        };
        let disabled = request.is_none() || connection_state != ConnectionState::Disconnected;
        let actions_view = cx.entity().clone();

        Button::new(gpui_kit::ElementId::Name(
            format!("{}-request-actions", mode.label().to_ascii_lowercase()).into(),
        ))
        .with_size(FORM_CONTROL_SIZE)
        .ghost()
        .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
        .tooltip(format!("Request actions for {request_name}"))
        .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
            let rename_view = actions_view.clone();
            let duplicate_view = actions_view.clone();
            let close_view = actions_view.clone();
            let delete_view = actions_view.clone();
            let notes_view = actions_view.clone();
            let notes_id = notes_id.clone();
            menu.item(PopupMenuItem::new(tr("Notes...")).icon(IconName::BookOpen).disabled(notes_id.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(id) = &notes_id { notes_view.update(cx, |this, cx| this.open_request_notes(id, window, cx)); }
                })).item(
                PopupMenuItem::new(tr("Rename"))
                    .icon(IconName::Replace)
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        rename_view.update(cx, |this, cx| {
                            this.rename_native_realtime_request(mode, window, cx);
                        });
                    }),
            )
            .item(
                PopupMenuItem::new(tr("Duplicate"))
                    .icon(IconName::Copy)
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        duplicate_view.update(cx, |this, cx| {
                            this.duplicate_native_realtime_request(mode, cx);
                        });
                    }),
            )
            .separator()
            .item(
                PopupMenuItem::new(tr("Close editor"))
                    .icon(IconName::Close)
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        close_view.update(cx, |this, cx| {
                            this.close_native_realtime_request(mode, window, cx);
                        });
                    }),
            )
            .item(
                PopupMenuItem::new(tr("Delete"))
                    .icon(IconName::Delete)
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        delete_view.update(cx, |this, cx| {
                            this.delete_native_realtime_request(mode, window, cx);
                        });
                    }),
            )
        }))
    }

    fn realtime_log_scroll(&self, kind: RealtimeLogKind) -> &ScrollHandle {
        match kind {
            RealtimeLogKind::Graphql => &self.graphql.subscription_log_scroll,
            RealtimeLogKind::Sse => &self.realtime.sse.log_scroll,
            RealtimeLogKind::SocketIo => &self.realtime.socketio.log_scroll,
            RealtimeLogKind::Mqtt => &self.realtime.mqtt.log_scroll,
        }
    }

    fn realtime_log_auto_scroll(&self, kind: RealtimeLogKind) -> bool {
        match kind {
            RealtimeLogKind::Graphql => self.graphql.subscription_log_auto_scroll,
            RealtimeLogKind::Sse => self.realtime.sse.log_auto_scroll,
            RealtimeLogKind::SocketIo => self.realtime.socketio.log_auto_scroll,
            RealtimeLogKind::Mqtt => self.realtime.mqtt.log_auto_scroll,
        }
    }

    fn realtime_log_is_empty(&self, kind: RealtimeLogKind) -> bool {
        match kind {
            RealtimeLogKind::Graphql => self.graphql.subscription_logs.is_empty(),
            RealtimeLogKind::Sse => self.realtime.sse.logs.is_empty(),
            RealtimeLogKind::SocketIo => self.realtime.socketio.logs.is_empty(),
            RealtimeLogKind::Mqtt => self.realtime.mqtt.logs.is_empty(),
        }
    }

    fn toggle_realtime_log_auto_scroll(&mut self, kind: RealtimeLogKind, cx: &mut Context<Self>) {
        let auto_scroll = match kind {
            RealtimeLogKind::Graphql => &mut self.graphql.subscription_log_auto_scroll,
            RealtimeLogKind::Sse => &mut self.realtime.sse.log_auto_scroll,
            RealtimeLogKind::SocketIo => &mut self.realtime.socketio.log_auto_scroll,
            RealtimeLogKind::Mqtt => &mut self.realtime.mqtt.log_auto_scroll,
        };
        *auto_scroll = !*auto_scroll;
        if *auto_scroll {
            self.realtime_log_scroll(kind).scroll_to_bottom();
        }
        cx.notify();
    }

    fn clear_realtime_log(&mut self, kind: RealtimeLogKind, cx: &mut Context<Self>) {
        match kind {
            RealtimeLogKind::Graphql => self.clear_graphql_subscription_logs(cx),
            RealtimeLogKind::Sse => self.clear_sse_logs(cx),
            RealtimeLogKind::SocketIo => self.clear_socketio_logs(cx),
            RealtimeLogKind::Mqtt => self.clear_mqtt_logs(cx),
        }
    }

    pub(in crate::gui::views::app_view) fn render_realtime_log_controls(
        &self,
        cx: &Context<Self>,
        kind: RealtimeLogKind,
    ) -> impl IntoElement {
        let prefix = match kind {
            RealtimeLogKind::Graphql => "graphql-subscription",
            RealtimeLogKind::Sse => "sse",
            RealtimeLogKind::SocketIo => "socketio",
            RealtimeLogKind::Mqtt => "mqtt",
        };
        let is_empty = self.realtime_log_is_empty(kind);
        let auto_scroll = self.realtime_log_auto_scroll(kind);

        h_flex()
            .gap_1()
            .child(Label::new(tr("Recent log")).text_xs().text_color(cx.theme().muted_foreground))
            .child(
                Button::new(gpui_kit::ElementId::Name(format!("{prefix}-log-clear").into()))
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(IconName::Delete).size(px(14.)))
                    .disabled(is_empty)
                    .accessibility_label(tr("Clear recent log"))
                    .tooltip(crate::gui::retention::LOG_RETENTION_HINT)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.clear_realtime_log(kind, cx);
                    })),
            )
            .child(
                Button::new(gpui_kit::ElementId::Name(format!("{prefix}-log-top").into()))
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(IconName::ChevronUp).size(px(14.)))
                    .disabled(is_empty)
                    .accessibility_label(tr("Scroll to the first log entry")).tooltip(tr("Scroll to the first log entry"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.realtime_log_scroll(kind).set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    })),
            )
            .child(
                Button::new(gpui_kit::ElementId::Name(format!("{prefix}-log-bottom").into()))
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(IconName::ChevronDown).size(px(14.)))
                    .disabled(is_empty)
                    .accessibility_label(tr("Scroll to the latest log entry")).tooltip(tr("Scroll to the latest log entry"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.realtime_log_scroll(kind).scroll_to_bottom();
                        cx.notify();
                    })),
            )
            .child(
                Button::new(gpui_kit::ElementId::Name(format!("{prefix}-log-auto").into()))
                    .xsmall()
                    .ghost()
                    .selected(auto_scroll)
                    .icon(Icon::new(IconName::CircleCheck).size(px(14.)))
                    .accessibility_label(tr("Follow new log entries")).tooltip(tr("Follow new log entries"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_realtime_log_auto_scroll(kind, cx);
                    })),
            )
    }

    pub(in crate::gui::views::app_view) fn render_log_row(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        row: RealtimeLogRow<'_>,
    ) -> impl IntoElement {
        let RealtimeLogRow {
            id,
            time,
            message,
            source,
            payload,
            original_bytes,
            file_slug,
            subject,
            target,
            expanded,
        } = row;
        let payload_for_copy: Arc<str> = payload.into();
        let payload_for_download = payload_for_copy.clone();
        let payload_view = expanded.then(|| {
            let preview = realtime_log_payload_preview(payload);
            v_flex()
                .size_full()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .when(preview.limited, |this| {
                    this.child(Self::response_preview_notice(cx))
                })
                .child(
                    div().flex_1().min_h_0().child(
                        TextView::markdown(
                            realtime_payload_view_id(&id, &preview.markdown),
                            preview.markdown)
                        .scrollable(true)
                        .selectable(true),
                    ),
                )
        });
        ListItem::new(gpui_kit::ElementId::Name(format!("{id}-row").into()))
            .w_full()
            .h(super::logs::realtime_log_row_height(expanded))
            .flex_shrink_0()
            .overflow_hidden()
            .px_3()
            .py_2()
            .child(
                v_flex()
                    .size_full()
                    .min_w_0()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .h(px(48.))
                            .flex_shrink_0()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(70.))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(time.to_string()),
                            )
                            .child(
                                div()
                                    .w(px(90.))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(source.to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .overflow_hidden()
                                    .text_sm()
                                    .child(super::logs::realtime_log_preview(message)),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("{id}-copy").into()))
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::Copy).size(px(13.)))
                                    .accessibility_label(tr("Copy retained display text")).tooltip(tr("Copy retained display text"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_realtime_log_payload(
                                            payload_for_copy.to_string(),
                                            subject,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("{id}-download").into()))
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::ArrowDown).size(px(13.)))
                                    .accessibility_label(tr("Download retained payload"))
                                    .tooltip(if original_bytes.is_some() { "Download original payload bytes (.bin)" } else { "Download retained display text" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(bytes) = &original_bytes {
                                            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
                                            this.prompt_write_bytes_file(bytes.to_vec(), format!("rustman-{file_slug}-{stamp}.bin"), "download", subject, cx);
                                        } else {
                                            this.download_realtime_log_payload(payload_for_download.to_string(), file_slug, subject, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("{id}-expand").into()))
                                    .xsmall()
                                    .ghost()
                                    .selected(expanded)
                                    .icon(Icon::new(IconName::ChevronDown).size(px(13.)))
                                    .accessibility_label(if expanded { "Collapse log payload" } else { "Inspect log payload" })
                                    .tooltip(if expanded {
                                        "Collapse log payload"
                                    } else {
                                        "Inspect log payload"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_realtime_log_entry(target, cx);
                                    })),
                            ),
                    )
                    .when_some(payload_view, |this, payload_view| {
                        this.child(
                            div()
                                .mt_2()
                                .h(px(180.))
                                .min_h(px(120.))
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .pt_2()
                                .child(payload_view),
                        )
                    }),
            )
    }

    pub(super) fn render_realtime_communication_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let active_request = self.active_request();
        let can_edit = active_request.method.eq_ignore_ascii_case("WS");
        let can_send = can_edit && active_request.ws_is_connected;
        let message_type = self.realtime.websocket_frame;
        let can_edit_text = can_edit && message_type == "Text";
        let payload_status = match self.current_websocket_payload(cx) {
            Ok(payload) => {
                let bytes = rustman_application::websocket_payload::bytes(&payload).len();
                if message_type == "Close" { format!("Code {}; {bytes} B reason", self.realtime.websocket_close_code) }
                else if bytes == 0 { tr("Empty payload (0 B)").into() }
                else { format!("{bytes} B") }
            }
            Err(_) if self.realtime.websocket_encoding == rustman_application::payloads::PayloadEncoding::Json
                && self.realtime.message_input.read(cx).value().trim().is_empty() => tr("Enter JSON payload").into(),
            Err(error) => error,
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex().items_center().justify_between().child(
                    self.render_section_header(
                        cx,
                        "Message",
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(payload_status))
                            .child(Label::new(tr("Frame")).text_xs().text_color(cx.theme().muted_foreground))
                            .child(
                                div().w(px(104.)).flex_shrink_0().child(
                                    Select::new(&self.realtime.message_type_select).small().disabled(!can_edit),
                                ),
                            )
                            .child(Label::new(tr("Encoding")).text_xs().text_color(cx.theme().muted_foreground))
                            .child(
                                div().w(px(88.)).flex_shrink_0().child(
                                    Select::new(&self.realtime.message_encoding_select).small().disabled(!can_edit_text),
                                ),
                            )
                            .child(
                                Button::new("realtime-send")
                                    .accessibility_label(tr("Send WebSocket message"))
                                    .xsmall()
                                    .with_variant(ButtonVariant::Primary)
                                    .icon(Icon::new(IconName::ArrowRight).size(px(14.)))
                                    .disabled(!can_send)
                                    .tooltip(if can_send {
                                        tr("Send WebSocket message")
                                    } else {
                                        "Connect the WebSocket before sending a message"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.send_websocket_message(cx);
                                    })),
                            )
                            .child(
                                Button::new("realtime-clear-input")
                                    .accessibility_label(tr("Clear message payload"))
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::Delete).size(px(14.)))
                                    .disabled(!can_edit)
                                    .tooltip(if can_edit {
                                        tr("Clear message payload")
                                    } else {
                                        "Select a stored WS request"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_websocket_message(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("realtime-docs")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                    .accessibility_label(tr("Open WebSocket documentation")).tooltip(tr("Open WebSocket documentation"))
                                    .on_click(|_, _, cx| {
                                        cx.open_url("https://docs.hoppscotch.io/documentation/features/realtime-api-testing/websocket");
                                    }),
                            )
                            .child(
                                Button::new("realtime-wrap")
                                    .xsmall()
                                    .ghost()
                                    .selected(self.realtime.websocket_message_soft_wrap)
                                    .disabled(!can_edit)
                                    .icon(Icon::new(IconName::Maximize).size(px(14.)))
                                    .accessibility_label(tr("Toggle WebSocket message line wrap")).tooltip(tr("Toggle WebSocket message line wrap"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_websocket_message_soft_wrap(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("realtime-prettify")
                                    .xsmall()
                                    .ghost()
                                    .disabled(!can_edit_text)
                                    .icon(Icon::new(IconName::Replace).size(px(14.)))
                                    .tooltip(if can_edit_text {
                                        "Format the text message as JSON"
                                    } else {
                                        tr("JSON formatting is available for text messages")
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.prettify_websocket_message(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("realtime-import")
                                    .accessibility_label(tr("Load WebSocket payload file"))
                                    .xsmall()
                                    .ghost()
                                    .disabled(!can_edit)
                                    .icon(Icon::new(IconName::File).size(px(14.)))
                                    .tooltip(if can_edit {
                                        "Load exact payload bytes from a file (max 256 KiB)"
                                    } else {
                                        "Select a stored WS request"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prompt_for_websocket_message_file(cx);
                                    })),
                            ),
                    ),
                ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_h_0()
                    .overflow_hidden()
                    .p(PANEL_PADDING)
                    .bg(cx.theme().background)
                    .child(self.render_editor_box(
                        cx,
                        "Payload",
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                Editor::new(&self.realtime.message_input)
                                    .h_full()
                                    .disabled(!can_edit),
                            ),
                    )),
            )
    }

    pub(super) fn render_realtime_protocols_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let active_request = self.active_request();
        if !active_request.method.eq_ignore_ascii_case("WS") {
            return self
                .render_empty_state(
                    cx,
                    "No WebSocket request selected",
                    "Create or select a WS request to configure its handshake.",
                )
                .into_any_element();
        }
        let can_edit = !active_request.is_pending && !active_request.ws_is_connected;
        let protocol_count = self
            .rest
            .websocket_protocols_editor
            .rows
            .iter()
            .filter(|row| !row.input.read(cx).value().trim().is_empty())
            .count();

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    &format!("WebSocket Protocols ({protocol_count})"),
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("websocket-protocols-clear")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(14.)))
                                .disabled(!can_edit || self.rest.websocket_protocols_editor.rows.is_empty())
                                .accessibility_label(tr("Clear WebSocket protocols")).tooltip(tr("Clear WebSocket protocols"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_websocket_protocols(cx);
                                })),
                        )
                        .child(
                            Button::new("websocket-protocols-add")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Plus).size(px(14.)))
                                .disabled(!can_edit)
                                .accessibility_label(tr("Add WebSocket protocol")).tooltip(tr("Add WebSocket protocol"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.append_websocket_protocol(window, cx);
                                })),
                        ),
                )
            )
            .child(
                v_flex()
                    .id("websocket-protocols-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .when(self.rest.websocket_protocols_editor.rows.is_empty(), |this| {
                        this.child(
                            self.render_empty_state(cx, "No WebSocket protocols yet",
                                "Add a protocol such as graphql-transport-ws."),
                        )
                    })
                    .children(
                        self.rest
                            .websocket_protocols_editor
                            .rows
                            .iter()
                            .enumerate()
                            .map(|(row_index, row)| {
                                let enabled = row.enabled;
                                ListItem::new(("websocket-protocol", row_index))
                                    .px_2()
                                    .py_1()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                Icon::new(IconName::Menu)
                                                    .size(px(13.))
                                                    .text_color(cx.theme().muted_foreground),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        Input::new(&row.input)
                                                            .w_full()
                                                            .disabled(!can_edit),
                                                    ),
                                            )
                                            .child(
                                                Button::new(("websocket-protocol-toggle", row_index))
                                                    .xsmall()
                                                    .ghost()
                                                    .selected(enabled)
                                                    .disabled(!can_edit)
                                                    .icon(
                                                        Icon::new(IconName::CircleCheck)
                                                            .size(px(14.)),
                                                    )
                                                    .tooltip(if enabled {
                                                        "Disable protocol"
                                                    } else {
                                                        "Enable protocol"
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.set_websocket_protocol_enabled(
                                                                row_index,
                                                                !enabled,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new(("websocket-protocol-remove", row_index))
                                                    .xsmall()
                                                    .ghost()
                                                    .disabled(!can_edit)
                                                    .icon(
                                                        Icon::new(IconName::Delete).size(px(14.)),
                                                    )
                                                    .accessibility_label(tr("Remove protocol")).tooltip(tr("Remove protocol"))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.remove_websocket_protocol(
                                                                row_index,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
                            }),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_realtime_log_panel_full(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        title: &str,
    ) -> impl IntoElement {
        let active_request = self.active_request();
        let can_clear = active_request.method.eq_ignore_ascii_case("WS")
            && !active_request.ws_messages.is_empty();
        v_flex()
            .flex_1()
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                self.render_section_header(
                    cx,
                    title,
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("realtime-log-clear")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(14.)))
                                .disabled(!can_clear)
                                .accessibility_label(tr("Clear recent log"))
                    .tooltip(crate::gui::retention::LOG_RETENTION_HINT)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.queue_gui_intent(
                                        GuiIntent::ClearWsMessages {
                                            request_id: this.rest.active_request_id.clone(),
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("realtime-log-top")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ChevronUp).size(px(14.)))
                                .disabled(active_request.ws_messages.is_empty())
                                .accessibility_label(tr("Scroll to the first WebSocket message")).tooltip(tr("Scroll to the first WebSocket message"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.realtime
                                        .websocket_log_scroll
                                        .set_offset(point(px(0.), px(0.)));
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("realtime-log-bottom")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ChevronDown).size(px(14.)))
                                .disabled(active_request.ws_messages.is_empty())
                                .accessibility_label(tr("Scroll to the latest WebSocket message")).tooltip(tr("Scroll to the latest WebSocket message"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.realtime.websocket_log_scroll.scroll_to_bottom();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("realtime-log-auto")
                                .xsmall()
                                .ghost()
                                .selected(self.realtime.websocket_log_auto_scroll)
                                .icon(Icon::new(IconName::CircleCheck).size(px(14.)))
                                .accessibility_label(tr("Follow new WebSocket messages")).tooltip(tr("Follow new WebSocket messages"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.realtime.websocket_log_auto_scroll =
                                        !this.realtime.websocket_log_auto_scroll;
                                    if this.realtime.websocket_log_auto_scroll {
                                        this.realtime.websocket_log_scroll.scroll_to_bottom();
                                    }
                                    cx.notify();
                                })),
                        ),
                ),
            )
            .child(
                self.render_virtual_log(
                    crate::gui::views::app_view::realtime::logs::TrafficScope::WebSocket,
                    active_request
                        .ws_messages
                        .iter()
                        .enumerate()
                        .map(|(index, _)| {
                            (
                                RealtimeLogTarget::WebSocket(index),
                                self.realtime.websocket_expanded_log_index == Some(index),
                            )
                        })
                        .collect(),
                    &self.realtime.websocket_log_scroll,
                    (
                        "No WebSocket messages yet",
                        "Connect and send a message to inspect traffic.",
                    ),
                    cx,
                ),
            )
    }
}
