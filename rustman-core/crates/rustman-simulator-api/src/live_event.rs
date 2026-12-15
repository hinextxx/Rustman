use crate::{SimulatorError, SimulatorKind};
use serde::{Deserialize, Serialize};

pub const MAX_LIVE_MESSAGE_BYTES: usize = 16 * 1024;
pub const MAX_LIVE_ATTACHMENTS: usize = 8;
pub const MAX_LIVE_ATTACHMENT_BYTES: usize = 256 * 1024;

/// Resolved payload data. Execution is explicit; receiver identities are never part of a preset.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "protocol", deny_unknown_fields)]
pub enum LiveServiceEvent {
    WebSocket { payload: WebSocketServicePayload },
    Sse { message: String, event: String, id: String },
    SocketIo { message: String, event: String, attachments: Vec<Vec<u8>> },
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "frame", deny_unknown_fields)]
pub enum WebSocketServicePayload {
    Text { content: String },
    Binary { bytes: Vec<u8> },
}

impl std::fmt::Debug for LiveServiceEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, message_bytes, attachment_count, attachment_bytes) = match self {
            Self::WebSocket { payload: WebSocketServicePayload::Text { content } } =>
                ("WebSocket Text", content.len(), 0, 0),
            Self::WebSocket { payload: WebSocketServicePayload::Binary { bytes } } =>
                ("WebSocket Binary", bytes.len(), 0, 0),
            Self::Sse { message, .. } => ("SSE", message.len(), 0, 0),
            Self::SocketIo { message, attachments, .. } => ("Socket.IO", message.len(),
                attachments.len(), attachments.iter().fold(0usize, |sum, b| sum.saturating_add(b.len()))),
        };
        f.debug_struct("LiveServiceEvent")
            .field("kind", &kind)
            .field("message_bytes", &message_bytes)
            .field("attachment_count", &attachment_count)
            .field("attachment_bytes", &attachment_bytes)
            .finish_non_exhaustive()
    }
}

impl LiveServiceEvent {
    pub fn validate(&self, kind: SimulatorKind) -> Result<(), SimulatorError> {
        let invalid = |message: &str| SimulatorError::InvalidConfiguration(message.into());
        let name_valid = |name: &str| !name.trim().is_empty() && name.len() <= 64
            && !name.chars().any(char::is_control);
        match (kind, self) {
            (SimulatorKind::WebSocket, Self::WebSocket { payload }) => {
                let len = match payload {
                    WebSocketServicePayload::Text { content } => content.len(),
                    WebSocketServicePayload::Binary { bytes } => bytes.len(),
                };
                if len > MAX_LIVE_MESSAGE_BYTES { return Err(invalid("Service payload exceeds 16 KiB")); }
            }
            (SimulatorKind::Sse, Self::Sse { message, event, id }) => {
                if message.len() > MAX_LIVE_MESSAGE_BYTES || !name_valid(event)
                    || id.len() > 128 || id.chars().any(char::is_control) {
                    return Err(invalid("SSE message: <=16 KiB; event: 1..64 bytes; ID: <=128 bytes without controls"));
                }
            }
            (SimulatorKind::SocketIo, Self::SocketIo { message, event, attachments }) => {
                if message.len() > MAX_LIVE_MESSAGE_BYTES || !name_valid(event)
                    || matches!(event.as_str(), "connect" | "connect_error" | "disconnect"
                        | "disconnecting" | "newListener" | "removeListener") {
                    return Err(invalid("Socket.IO JSON: <=16 KiB; non-reserved event: 1..64 bytes without controls"));
                }
                if attachments.len() > MAX_LIVE_ATTACHMENTS || attachments.iter()
                    .try_fold(0usize, |sum, bytes| sum.checked_add(bytes.len()))
                    .is_none_or(|sum| sum > MAX_LIVE_ATTACHMENT_BYTES) {
                    return Err(invalid("Choose at most 8 attachments totaling at most 256 KiB"));
                }
            }
            _ => return Err(invalid("Event protocol does not match the running service")),
        }
        Ok(())
    }
}
