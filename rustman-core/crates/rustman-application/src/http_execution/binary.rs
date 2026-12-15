//! Exact retained transport-body bytes, independent of text presentation.
use base64::{Engine, engine::general_purpose::STANDARD};
use std::sync::Arc;

pub const BINARY_PREVIEW_BYTES: usize = 4096;
const MAX_RETAINED_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub struct HttpBinaryBody {
    bytes: Option<Arc<[u8]>>,
    received_bytes: usize,
    media_type: String,
}
impl std::fmt::Debug for HttpBinaryBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpBinaryBody")
            .field("received_bytes", &self.received_bytes)
            .field("retained", &self.bytes.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryDecoding {
    Hex,
    Base64,
    Utf8,
}

pub struct BinaryPreview {
    pub text: String,
    pub shown_bytes: usize,
    pub total_bytes: usize,
}

impl HttpBinaryBody {
    pub(super) fn capture(bytes: Vec<u8>, media_type: String) -> Self {
        Self {
            received_bytes: bytes.len(),
            bytes: (bytes.len() <= MAX_RETAINED_BYTES).then(|| Arc::from(bytes)),
            media_type: media_type.chars().take(256).collect(),
        }
    }
    pub fn bytes(&self) -> Result<&[u8], &'static str> {
        self.bytes
            .as_deref()
            .ok_or("Binary body exceeds the 16 MiB retention limit; exact bytes are unavailable")
    }
    pub fn media_type(&self) -> &str {
        &self.media_type
    }
    pub fn received_bytes(&self) -> usize {
        self.received_bytes
    }
    pub fn retained_bytes(&self) -> usize {
        self.bytes.as_ref().map_or(0, |b| b.len()) + self.media_type.len()
    }

    pub fn preview(&self, decoding: BinaryDecoding) -> Result<BinaryPreview, &'static str> {
        let bytes = self.bytes()?;
        let mut end = bytes.len().min(BINARY_PREVIEW_BYTES);
        let text = match decoding {
            BinaryDecoding::Hex => hex_preview(&bytes[..end]),
            BinaryDecoding::Base64 => STANDARD.encode(&bytes[..end]),
            BinaryDecoding::Utf8 => {
                let text = std::str::from_utf8(bytes)
                    .map_err(|_| "Body is not valid UTF-8; no lossy replacement was applied")?;
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text[..end].to_string()
            }
        };
        Ok(BinaryPreview {
            text,
            shown_bytes: end,
            total_bytes: bytes.len(),
        })
    }
}

pub(super) fn is_binary(body: &[u8], media_type: Option<&str>) -> bool {
    if std::str::from_utf8(body).is_err() || body.contains(&0) {
        return true;
    }
    media_type.is_some_and(|kind| {
        let kind = kind.to_ascii_lowercase();
        !kind.starts_with("text/")
            && !kind.ends_with("json")
            && !kind.ends_with("xml")
            && !matches!(
                kind.as_str(),
                "application/javascript" | "application/x-www-form-urlencoded"
            )
    })
}

fn hex_preview(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len().saturating_mul(3));
    for (index, byte) in bytes.iter().enumerate() {
        if index != 0 {
            result.push(' ');
        }
        write!(&mut result, "{byte:02X}").expect("String formatting");
    }
    result
}
