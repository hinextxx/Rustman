//! Bounded application file decoding with workspace/request/local-edit ownership.
use super::*;
use rustman_application::{
    payloads::{self, PayloadEncoding},
    websocket_payload as policy,
};

enum FileTarget {
    Websocket {
        id: String,
        frame: &'static str,
        encoding: PayloadEncoding,
        code: u16,
        original: String,
        generation: u64,
    },
    Coap(coap::payload::FileTarget),
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn prompt_for_protocol_payload_file(
        &mut self,
        mode: RealtimeMode,
        cx: &mut Context<Self>,
    ) {
        if self.shutdown_pending || self.workspaces.frozen {
            return;
        }
        let (target, encoding, limit) = match mode {
            RealtimeMode::WebSocket if self.active_request().method == "WS" => {
                self.realtime.payload_file_generation =
                    self.realtime.payload_file_generation.wrapping_add(1);
                (
                    FileTarget::Websocket {
                        id: self.rest.active_request_id.clone(),
                        frame: self.realtime.websocket_frame,
                        encoding: self.realtime.websocket_encoding,
                        code: self.realtime.websocket_close_code,
                        original: self.realtime.message_input.read(cx).value().to_string(),
                        generation: self.realtime.payload_file_generation,
                    },
                    self.realtime.websocket_encoding,
                    payloads::MAX_PAYLOAD_BYTES,
                )
            }
            RealtimeMode::Coap => {
                let Some(target) = self.coap.update(cx, |view, cx| view.begin_payload_file(cx))
                else {
                    self.set_local_error_message(
                        "Wait for the current CoAP operation before loading a file",
                        cx,
                    );
                    return;
                };
                let encoding = target.encoding;
                (FileTarget::Coap(target), encoding, 64 * 1024)
            }
            _ => {
                self.set_local_error_message("Select a request before loading a payload", cx);
                return;
            }
        };
        let workspace = self.workspaces.identity();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                format!(
                    "Load {} payload (max {} KiB)",
                    encoding.label(),
                    limit / 1024
                )
                .into(),
            ),
        });
        cx.spawn(async move |owner, cx| {
            let path = match picker.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                result => {
                    let _ = owner.update(cx, |this, cx| {
                        this.restore_workspace_focus(cx);
                        if matches!(result, Ok(Ok(None))) {
                            this.set_local_toast_message(
                                "File selection canceled; payload unchanged",
                                cx,
                            );
                        } else {
                            this.set_local_error_message("Could not select a payload file", cx);
                        }
                    });
                    return;
                }
            };
            let Some(path) = path else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    payloads::read_file_with_limit(&path, limit)
                        .and_then(|bytes| payloads::file_input(encoding, bytes))
                })
                .await;
            let _ = owner.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                let matches = match &target {
                    FileTarget::Websocket {
                        id,
                        frame,
                        encoding,
                        code,
                        original,
                        generation,
                    } => {
                        this.rest.active_request_id == *id
                            && this.active_request().method == "WS"
                            && this.realtime.websocket_frame == *frame
                            && this.realtime.websocket_encoding == *encoding
                            && this.realtime.websocket_close_code == *code
                            && this.realtime.payload_file_generation == *generation
                            && this.realtime.message_input.read(cx).value() == original.as_str()
                    }
                    FileTarget::Coap(target) => this.coap.read(cx).accepts_payload_file(target, cx),
                };
                if this.shutdown_pending
                    || this.workspaces.frozen
                    || this.workspaces.identity() != workspace
                    || this.active_module != AppModule::Realtime
                    || this.realtime.mode != mode
                    || !matches
                {
                    this.set_local_toast_message(
                        "Payload target changed; file was not applied",
                        cx,
                    );
                    return;
                }
                let result = result.and_then(|input| {
                    match &target {
                        FileTarget::Websocket {
                            frame,
                            encoding,
                            code,
                            ..
                        } => {
                            policy::prepare(frame, *encoding, &input, *code)?;
                        }
                        FileTarget::Coap(_) => {
                            rustman_application::coap::prepare_payload(encoding, &input)?;
                        }
                    }
                    Ok(input)
                });
                match result {
                    Ok(input) => {
                        match &target {
                            FileTarget::Websocket { .. } => {
                                let editor = this.realtime.message_input.clone();
                                this.rest.is_hydrating_editor = true;
                                let applied = cx
                                    .update_window(this.window_handle, |_, window, app| {
                                        editor.update(app, |state, cx| {
                                            state.set_value(input, window, cx)
                                        })
                                    })
                                    .is_ok();
                                this.rest.is_hydrating_editor = false;
                                if !applied {
                                    this.set_local_error_message(
                                        "Payload window is unavailable; file was not applied",
                                        cx,
                                    );
                                    return;
                                }
                                this.realtime.payload_file_generation =
                                    this.realtime.payload_file_generation.wrapping_add(1);
                                if !this.queue_websocket_payload(true, cx) {
                                    return;
                                }
                            }
                            FileTarget::Coap(target) => {
                                let editor = this.coap.clone();
                                let applied =
                                    cx.update_window(this.window_handle, |_, window, app| {
                                        editor.update(app, |view, cx| {
                                            view.apply_payload_file(target, input, window, cx)
                                        })
                                    });
                                if !matches!(applied, Ok(true)) {
                                    this.set_local_toast_message(
                                        "Payload target changed; file was not applied",
                                        cx,
                                    );
                                    return;
                                }
                            }
                        }
                        this.set_local_toast_message(
                            format!("Loaded {} payload; not sent or saved", encoding.label()),
                            cx,
                        );
                    }
                    Err(error) => this
                        .set_local_error_message(format!("Payload file not loaded: {error}"), cx),
                }
            });
        })
        .detach();
    }
}
