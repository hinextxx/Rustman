use super::*;
use gpui_kit::component::{WindowExt, text::TextView};
use rustman_application::{
    captured_payload::{CapturedKind, CapturedPayload},
    domain::request::ProtocolDefinition,
    payload_examples::OperationPayload,
    payloads::{self, PayloadEncoding},
    sockets::{SocketEncoding, SocketEncodingExt},
};

pub(super) fn capture(row: crate::gui::traffic::TrafficRow<'_>) -> Result<CapturedPayload, String> {
    let kind = match row.semantics {
        "websocket-text-frame" => CapturedKind::WebSocketText,
        "websocket-binary-frame" => CapturedKind::WebSocketBinary,
        "mqtt-payload" => CapturedKind::Mqtt,
        "tcp-stream-fragment" => CapturedKind::Tcp,
        "udp-datagram" => CapturedKind::Udp,
        "serial-stream-fragment" => CapturedKind::Serial,
        "socketio-single-json-argument" => return CapturedPayload::socketio_argument(row.bytes.ok_or("Exact envelope was not retained")?),
        _ => return Err("This row has no qualified outbound mapping; copy/export remains available. Socket.IO envelopes, SSE and control frames are not payload drafts.".into()),
    };
    let bytes = row.bytes.ok_or("Exact payload bytes were not retained")?.to_vec();
    let result = CapturedPayload { kind, bytes }; result.validate()?; Ok(result)
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn current_realtime_payload(&self, cx: &Context<Self>) -> Result<CapturedPayload, String> {
        if self.realtime_editor_busy(self.realtime.mode, cx) { return Err("Disconnect the client before replacing or storing payload drafts".into()); }
        let id = self.realtime_editor_request_id(self.realtime.mode, cx).ok_or("Create a request first")?;
        let mut definition = self.view.request_by_id(&id).ok_or("Request is unavailable")?.definition.clone();
        match &mut definition.protocol {
            ProtocolDefinition::Websocket(ws) => {
                ws.payload = self.current_websocket_payload(cx)?;
            }
            ProtocolDefinition::Mqtt(mqtt) => {
                mqtt.publish_encoding = self.realtime.store.drafts.mqtt_encoding;
                mqtt.publish.message = self.realtime.mqtt_message_input.read(cx).value().to_string();
            }
            ProtocolDefinition::Tcp(socket) => *socket = self.realtime.tcp.draft(cx),
            ProtocolDefinition::Udp(socket) => *socket = self.realtime.udp.draft(cx),
            ProtocolDefinition::Serial(_) => return self.serial.read(cx).example_payload(cx),
            ProtocolDefinition::SocketIo(_) => {
                if self.realtime.socketio.message_type_select.read(cx).selected_value() != Some(&"JSON")
                    || !self.realtime.store.drafts.socketio_attachments.is_empty() {
                    return Err("Select Socket.IO JSON and remove attachments explicitly before replacement".into());
                }
                // A replacement may repair an empty/unfinished JSON draft. Storage
                // and application validate the candidate, not these original bytes.
                return Ok(CapturedPayload { kind: CapturedKind::SocketIoJson,
                    bytes: self.realtime.socketio_message_input.read(cx).value().as_bytes().to_vec() });
            },
            _ => {}
        }
        CapturedPayload::from_definition(&definition.protocol)
    }

    pub(in crate::gui::views::app_view) fn apply_reused_payload(&mut self, payload: &CapturedPayload, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.current_realtime_payload(cx)?;
        let id = self.realtime_editor_request_id(self.realtime.mode, cx).ok_or("Request unavailable")?;
        if self.workspaces.frozen || self.shutdown_pending { return Err("Workspace is unavailable".into()); }
        let protocol = &self.view.request_by_id(&id).ok_or("Request unavailable")?.definition.protocol;
        payload.validate()?;
        if !payload.belongs_to(protocol) { return Err("Select a request with the captured payload's protocol".into()); }
        match payload.kind {
            CapturedKind::WebSocketText | CapturedKind::WebSocketBinary => {
                if !self.queue_gui_intent(GuiIntent::SetWsCapturedPayload { request_id: id, payload: payload.clone() }, cx) { return Err("Payload edit could not be queued".into()); }
                let text = if payload.kind == CapturedKind::WebSocketText { String::from_utf8(payload.bytes.clone()).map_err(|_| "Invalid text")? } else { SocketEncoding::Hex.display(&payload.bytes) };
                self.realtime.websocket_frame = if payload.kind == CapturedKind::WebSocketText { "Text" } else { "Binary" };
                self.realtime.websocket_encoding = if payload.kind == CapturedKind::WebSocketText { PayloadEncoding::Text } else { PayloadEncoding::Hex };
                self.install_websocket_input(text, window, cx);
            }
            CapturedKind::Mqtt => {
                let text = payloads::file_input(PayloadEncoding::Hex, payload.bytes.clone())?;
                self.realtime.store.drafts.mqtt_encoding = PayloadEncoding::Hex;
                self.realtime.store.drafts.mqtt_message = text.clone();
                self.realtime.mqtt.message_type_select.update(cx, |state, cx| state.set_selected_value(&"Hex", window, cx));
                self.realtime.mqtt_message_input.update(cx, |state, cx| state.set_value(text, window, cx));
                if !self.queue_native_realtime_update(RealtimeMode::Mqtt, cx) { return Err("Payload edit could not be queued; draft remains local".into()); }
            }
            CapturedKind::Tcp | CapturedKind::Udp => {
                let udp = payload.kind == CapturedKind::Udp;
                self.socket_state(udp).replace_payload(SocketEncoding::Hex.display(&payload.bytes), window, cx);
                self.socket_input_changed(udp, cx);
            }
            CapturedKind::Serial => self.serial.update(cx, |view, cx| view.replace_payload(payload, window, cx))?,
            CapturedKind::SocketIoJson => {
                let text = String::from_utf8(payload.bytes.clone()).map_err(|_| "Invalid Socket.IO JSON")?;
                self.realtime.store.drafts.socketio_message = text.clone();
                self.realtime.socketio_message_input.update(cx, |state, cx| state.set_value(text, window, cx));
                if !self.queue_native_realtime_update(RealtimeMode::SocketIo, cx) { return Err("Payload edit could not be queued; draft remains local".into()); }
            },
        }
        self.schedule_gui_session_save(cx);
        Ok(())
    }

    pub(super) fn review_captured_payload(&mut self, payload: CapturedPayload, example: bool, window: &mut Window, cx: &mut Context<Self>) {
        let original = match self.current_realtime_payload(cx) { Ok(value) => value, Err(error) => { self.set_local_error_message(error, cx); return; } };
        let identity = self.workspaces.identity();
        let request = self.realtime_editor_request_id(self.realtime.mode, cx);
        let mode = self.realtime.mode;
        let Some(definition) = request.as_ref().and_then(|id| self.view.request_by_id(id)) else { return; };
        if !payload.belongs_to(&definition.definition.protocol) { self.set_local_error_message("Captured row belongs to another protocol", cx); return; }
        window.close_dialog(cx);
        if example {
            self.open_payload_examples_with_capture(Some(OperationPayload::Captured(payload)), window, cx);
            return;
        }
        let owner = cx.entity();
        let preview = SocketEncoding::Hex.display(&payload.bytes[..payload.bytes.len().min(512)]);
        let token = uuid::Uuid::new_v4();
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let owner = owner.clone(); let identity = identity.clone(); let request = request.clone(); let original = original.clone(); let replacement = payload.clone();
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            layout.frame(dialog).title(tr("Replace payload draft with captured bytes"))
                .child(format!("{:?} | {} exact bytes | preview up to 512 bytes", payload.kind, payload.bytes.len()))
                .child("Only payload and its encoding change. Endpoint, event/topic, MQTT QoS/retain, authentication and framing/suffix settings stay untouched. TCP and Serial bytes are arbitrary receive fragments, not message boundaries. Socket.IO reuses one canonical JSON argument, never the event name, ACK or attachments. Review send settings before sending. Text templates may resolve on Send.")
                .child(layout.pane(px(180.)).child(TextView::markdown(ElementId::Name(format!("reuse-{token}").into()), markdown_code_block("text", &preview)).scrollable(true).selectable(true)))
                .child(Button::new("confirm-captured-replacement").primary().label(tr("Replace payload only")).on_click(move |_, window, cx| owner.update(cx, |view, cx| {
                    if view.workspaces.identity() != identity || view.realtime.mode != mode || view.realtime_editor_request_id(mode, cx) != request || view.current_realtime_payload(cx).ok().as_ref() != Some(&original) {
                        view.set_local_error_message("Payload target changed; reopen review", cx); return;
                    }
                    match view.apply_reused_payload(&replacement, window, cx) {
                        Ok(()) => { window.close_dialog(cx); view.set_local_toast_message("Payload draft replaced; nothing sent. Save remains explicit.", cx); }
                        Err(error) => view.set_local_error_message(error, cx),
                    }
                })))
        });
    }
}
