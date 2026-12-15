//! Retained payload bytes are separate from the human-readable traffic preview.
use crate::gui::retention::{clip_text, LOG_FIELD_BYTES};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct WsMessageItem {
    pub timestamp: String,
    pub sender: String,
    pub content: String,
    pub frame_type: String,
    pub payload_size: usize,
    pub bytes: Option<Arc<[u8]>>,
}

impl WsMessageItem {
    pub fn from_payload(timestamp: String, sender: String, kind: &str, payload: &[u8]) -> Self {
        let kind = kind.to_ascii_lowercase();
        let retainable = matches!(kind.as_str(), "text" | "binary" | "ping" | "pong");
        let bytes = (retainable && payload.len() <= LOG_FIELD_BYTES).then(|| payload.into());
        let prefix = &payload[..payload.len().min(LOG_FIELD_BYTES)];
        let display =
            if kind == "binary" || (kind != "text" && std::str::from_utf8(prefix).is_err()) {
                use std::fmt::Write as _;
                let mut hex = String::new();
                for (index, byte) in prefix.iter().enumerate() {
                    if index > 0 {
                        hex.push(' ');
                    }
                    write!(hex, "{byte:02X}").expect("writing into a String cannot fail");
                }
                hex
            } else {
                String::from_utf8_lossy(prefix).into_owned()
            };
        let mut content = clip_text(display);
        if retainable && bytes.is_none() {
            content.push_str(&format!(
                "\n[Original payload unavailable: {} bytes exceeds the 64 KiB per-frame retention limit]",
                payload.len()
            ));
        }
        Self {
            timestamp,
            sender,
            content,
            frame_type: kind,
            payload_size: payload.len(),
            bytes,
        }
    }

    pub fn retained_bytes(&self) -> usize {
        self.timestamp.len()
            + self.sender.len()
            + self.content.len()
            + self.frame_type.len()
            + self.bytes.as_ref().map_or(0, |bytes| bytes.len())
    }
}
