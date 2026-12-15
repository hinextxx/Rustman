//! Read-only bounded previews; exports use the unchanged retained response bytes.
use crate::{
    protocol::coap::CoapResponse,
    sockets::{SocketEncoding, SocketEncodingExt},
};

const TEXT_BYTES: usize = 32 * 1024;
const TEXT_LINES: usize = 400;
const HEX_BYTES: usize = 4096;

pub struct RetainedResponse {
    pub response: CoapResponse,
    pub text: Option<String>,
    pub json: bool,
    pub hex: String,
    pub options: String,
    pub limited: bool,
}

impl RetainedResponse {
    pub fn new(response: CoapResponse) -> Self {
        let text = std::str::from_utf8(&response.payload)
            .ok()
            .map(bounded_text);
        // IgnoredAny validates full JSON syntax without rebuilding numbers or allocating a tree.
        let json = !response.payload.is_empty()
            && serde_json::from_slice::<serde::de::IgnoredAny>(&response.payload).is_ok();
        let count = response.payload.len().min(HEX_BYTES);
        let hex = SocketEncoding::Hex.display(&response.payload[..count]);
        let options = response
            .options
            .iter()
            .map(|(id, bytes)| format!("{id}: {}", SocketEncoding::Hex.display(bytes)))
            .collect::<Vec<_>>()
            .join("\n");
        let limited = count < response.payload.len()
            || text
                .as_ref()
                .is_some_and(|preview| preview.len() < response.payload.len())
            || options.len() > TEXT_BYTES;
        Self {
            response,
            text,
            json,
            hex,
            options: bounded_text(&options),
            limited,
        }
    }

    pub fn preview(&self, tab: usize) -> &str {
        if tab == 3 {
            return if self.options.is_empty() {
                "No response options"
            } else {
                &self.options
            };
        }
        if self.response.payload.is_empty() {
            return "Empty payload (0 B)";
        }
        match tab {
            1 => &self.hex,
            2 if !self.json => "JSON view requires a complete valid JSON payload",
            _ => self
                .text
                .as_deref()
                .unwrap_or("Payload is not UTF-8; use Hex or export the original bytes"),
        }
    }
}

fn bounded_text(text: &str) -> String {
    let mut end = text.len().min(TEXT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let end = text[..end]
        .match_indices('\n')
        .nth(TEXT_LINES - 1)
        .map_or(end, |(offset, _)| offset);
    text[..end].to_owned()
}
