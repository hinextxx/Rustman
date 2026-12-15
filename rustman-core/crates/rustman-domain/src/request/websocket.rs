//! Saved handshake and outbound input, separate from live sessions and received messages.
use super::{Authorization, InputRow, InputValue, PayloadEncoding, RequestPolicy, Scripts};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebSocketDefinition {
    #[serde(default, skip_serializing_if = "crate::authentication::HttpSecurity::is_default")]
    pub security: crate::authentication::HttpSecurity,
    pub url: String,
    pub parameters: Vec<InputRow>,
    pub headers: Vec<InputRow>,
    pub auth: Authorization,
    pub scripts: Scripts,
    pub policy: RequestPolicy,
    pub subprotocols: Vec<InputValue>,
    pub payload: WebSocketPayload,
    #[serde(default = "text_encoding")]
    pub payload_encoding: PayloadEncoding,
}

impl Default for WebSocketDefinition {
    fn default() -> Self {
        Self {
            security: Default::default(),
            url: String::new(),
            parameters: Vec::new(),
            headers: Vec::new(),
            auth: Authorization::None,
            scripts: Scripts::default(),
            policy: RequestPolicy::default(),
            subprotocols: Vec::new(),
            payload_encoding: PayloadEncoding::Text,
            payload: WebSocketPayload::Text {
                content: String::new(),
            },
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WebSocketPayload {
    Text { content: String },
    Binary { bytes: Vec<u8> },
    Ping { bytes: Vec<u8> },
    Pong { bytes: Vec<u8> },
    Close { code: u16, reason: String },
}

impl std::fmt::Debug for WebSocketPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, size) = match self {
            Self::Text { content } => ("Text", content.len()),
            Self::Binary { bytes } => ("Binary", bytes.len()),
            Self::Ping { bytes } => ("Ping", bytes.len()),
            Self::Pong { bytes } => ("Pong", bytes.len()),
            Self::Close { reason, .. } => ("Close", reason.len()),
        };
        f.debug_struct(kind).field("payload_bytes", &size).finish_non_exhaustive()
    }
}

fn text_encoding() -> PayloadEncoding { PayloadEncoding::Text }
