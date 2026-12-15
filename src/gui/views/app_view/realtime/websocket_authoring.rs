//! The GUI owns unfinished input; application policy owns exact-byte admission.
use super::*;
use rustman_application::{
    domain::request::WebSocketPayload,
    payloads::{self, PayloadEncoding},
    websocket_payload as policy,
};

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn current_websocket_payload(
        &self,
        cx: &App,
    ) -> Result<WebSocketPayload, String> {
        policy::prepare(
            self.realtime.websocket_frame,
            self.realtime.websocket_encoding,
            &self.realtime.message_input.read(cx).value(),
            self.realtime.websocket_close_code,
        )
    }

    pub(in crate::gui::views::app_view) fn queue_websocket_payload(
        &mut self,
        explicit: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active_request().method != "WS" {
            return true;
        }
        let payload = match self.current_websocket_payload(cx) {
            Ok(payload) => payload,
            Err(error) => {
                if explicit {
                    self.set_local_error_message(error, cx);
                } else {
                    cx.notify();
                }
                return false;
            }
        };
        self.queue_gui_intent(
            GuiIntent::SetWsPayload {
                request_id: self.rest.active_request_id.clone(),
                payload,
                encoding: self.realtime.websocket_encoding,
            },
            cx,
        )
    }

    pub(super) fn change_websocket_authoring(
        &mut self,
        kind: &'static str,
        encoding: PayloadEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.realtime.message_input.read(cx).value().to_string();
        let converted = if input.is_empty() {
            Ok(String::new())
        } else {
            self.current_websocket_payload(cx).and_then(|payload| {
                payloads::file_input(encoding, policy::bytes(&payload).to_vec())
            })
        };
        let result = converted.and_then(|input| {
            if !input.is_empty() || encoding != PayloadEncoding::Json || kind != "Text" {
                policy::prepare(kind, encoding, &input, self.realtime.websocket_close_code)?;
            }
            Ok(input)
        });
        match result {
            Ok(input) => {
                self.realtime.websocket_frame = kind;
                self.realtime.websocket_encoding = encoding;
                self.install_websocket_input(input, window, cx);
                self.queue_websocket_payload(false, cx);
            }
            Err(error) => {
                self.install_websocket_input(input, window, cx);
                self.set_local_error_message(format!("Payload conversion rejected: {error}"), cx);
            }
        }
    }

    pub(in crate::gui::views::app_view) fn install_websocket_input(
        &mut self,
        input: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.realtime.payload_file_generation =
            self.realtime.payload_file_generation.wrapping_add(1);
        self.rest.is_hydrating_editor = true;
        self.realtime.message_type_select.update(cx, |state, cx| {
            state.set_selected_value(&self.realtime.websocket_frame, window, cx)
        });
        self.realtime
            .message_encoding_select
            .update(cx, |state, cx| {
                state.set_selected_value(&self.realtime.websocket_encoding.label(), window, cx)
            });
        self.realtime
            .message_input
            .update(cx, |state, cx| state.set_value(input, window, cx));
        let owner = cx.entity();
        cx.defer(move |cx| owner.update(cx, |this, _| this.rest.is_hydrating_editor = false));
        cx.notify();
    }
}
