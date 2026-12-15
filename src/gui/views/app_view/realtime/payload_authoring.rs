//! Bounded binary authoring without retaining source paths or transport details.
use super::*;
use gpui_kit::component::Disableable;
use rustman_application::{domain::request::BinaryAttachment, payloads};

pub(in crate::gui::views::app_view) fn message_status(encoding: payloads::PayloadEncoding, input: &str) -> String {
    if endpoint_contains_template(input) {
        return "Templated payload; validated after resolution".into();
    }
    payloads::authoring_status(encoding, input, payloads::MAX_PAYLOAD_BYTES)
}

pub(in crate::gui::views::app_view) fn socket_message_status(
    encoding: rustman_application::sockets::SocketEncoding,
    input: &str,
    limit: usize,
    empty_allowed: bool,
) -> String {
    use rustman_application::sockets::SocketEncodingExt;
    if input.len() > limit.saturating_mul(4) {
        return format!("Payload input exceeds {limit} B send limit");
    }
    match encoding.decode(input) {
        Ok(bytes) if bytes.len() > limit => format!("Payload exceeds {limit} B"),
        Ok(bytes) if bytes.is_empty() && !empty_allowed => "Enter payload (at least 1 B)".into(),
        Ok(bytes) if bytes.is_empty() => tr("Empty payload (0 B)").into(),
        Ok(bytes) => format!("{} B", bytes.len()),
        Err(error) => error.user_message(),
    }
}

impl RustmanAppView {
    pub(super) fn render_socketio_attachments(&self, cx: &Context<Self>) -> impl IntoElement {
        let attachments = &self.realtime.store.drafts.socketio_attachments;
        h_flex().flex_wrap().gap_1().px(PANEL_PADDING).py_1().child(
            Button::new("socketio-add-attachment").small().ghost().icon(IconName::Plus)
                .label(tr("Attach file")).disabled(attachments.len() >= 8)
                .tooltip("Up to 8 files, 256 KiB total. Sent as argument 2: an array of binary attachments; the message is argument 1.")
                .on_click(cx.listener(|this, _, _, cx| this.prompt_socketio_attachment(cx)))
        ).children(attachments.iter().enumerate().map(|(index, attachment)| {
            let name: String = attachment.name.chars().take(24).collect();
            Button::new(("socketio-attachment", index)).small().outline()
                .label(format!("{name} - {} B", attachment.bytes.len())).icon(IconName::Close)
                .tooltip(format!("Remove attachment {}: {}", index + 1, attachment.name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if index < this.realtime.store.drafts.socketio_attachments.len() {
                        this.realtime.store.drafts.socketio_attachments.remove(index);
                        this.realtime.payload_file_generation = this.realtime.payload_file_generation.wrapping_add(1);
                        this.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                        cx.notify();
                    }
                }))
        }))
    }

    fn prompt_socketio_attachment(&mut self, cx: &mut Context<Self>) {
        let Some(request_id) = self.realtime.store.drafts.socketio_request_id.clone() else {
            self.set_local_error_message("Create a Socket.IO request before attaching files", cx);
            return;
        };
        let workspace = self.workspaces.identity();
        let original = self.realtime.store.drafts.socketio_attachments.clone();
        self.realtime.payload_file_generation =
            self.realtime.payload_file_generation.wrapping_add(1);
        let generation = self.realtime.payload_file_generation;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach binary files (8 files, 256 KiB total)".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) => {
                    cx.background_executor()
                        .spawn(async move {
                            let mut attachments = original;
                            if paths.len().saturating_add(attachments.len()) > 8 {
                                return Err("Choose at most 8 attachments".to_string());
                            }
                            for path in paths {
                                let name = path
                                    .file_name()
                                    .and_then(|name| name.to_str())
                                    .ok_or("Attachment needs a UTF-8 filename")?
                                    .to_string();
                                attachments.push(BinaryAttachment {
                                    name,
                                    bytes: payloads::read_file(&path)?,
                                });
                                payloads::validate_attachments(&attachments)?;
                            }
                            Ok(Some(attachments))
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err("Could not select attachments".into()),
            };
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                if this.shutdown_pending
                    || this.workspaces.frozen
                    || this.workspaces.identity() != workspace
                    || this.realtime.payload_file_generation != generation
                    || this.realtime.store.drafts.socketio_request_id.as_deref()
                        != Some(request_id.as_str())
                {
                    this.set_local_toast_message(
                        "Attachment target changed; files were not applied",
                        cx,
                    );
                    return;
                }
                match result {
                    Ok(Some(attachments)) => {
                        this.realtime.store.drafts.socketio_attachments = attachments;
                        this.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                        this.set_local_toast_message("Attachments loaded; nothing emitted", cx);
                    }
                    Ok(None) => this.set_local_toast_message(
                        "File selection canceled; attachments unchanged",
                        cx,
                    ),
                    Err(error) => {
                        this.set_local_error_message(format!("Attachments not loaded: {error}"), cx)
                    }
                }
            });
        })
        .detach();
    }
}
