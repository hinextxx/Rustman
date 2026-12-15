//! Exact-byte authoring policy; frame type is separate from editor encoding.
use crate::{
    domain::request::{PayloadEncoding, WebSocketDefinition, WebSocketPayload},
    payloads,
    protocol::WebSocketMessage,
};

pub fn frame(payload: &WebSocketPayload) -> &'static str {
    match payload {
        WebSocketPayload::Text { .. } => "Text",
        WebSocketPayload::Binary { .. } => "Binary",
        WebSocketPayload::Ping { .. } => "Ping",
        WebSocketPayload::Pong { .. } => "Pong",
        WebSocketPayload::Close { .. } => "Close",
    }
}

pub fn bytes(payload: &WebSocketPayload) -> &[u8] {
    match payload {
        WebSocketPayload::Text { content } => content.as_bytes(),
        WebSocketPayload::Binary { bytes }
        | WebSocketPayload::Ping { bytes }
        | WebSocketPayload::Pong { bytes } => bytes,
        WebSocketPayload::Close { reason, .. } => reason.as_bytes(),
    }
}

pub fn close_code(payload: &WebSocketPayload) -> u16 {
    match payload {
        WebSocketPayload::Close { code, .. } => *code,
        _ => 1000,
    }
}

/// Unmasked frame payload, excluding framing headers; Close includes its code.
pub fn wire_bytes(payload: &WebSocketPayload) -> std::borrow::Cow<'_, [u8]> {
    match payload {
        WebSocketPayload::Close { code, reason } => {
            let mut bytes = code.to_be_bytes().to_vec();
            bytes.extend_from_slice(reason.as_bytes());
            std::borrow::Cow::Owned(bytes)
        }
        _ => std::borrow::Cow::Borrowed(bytes(payload)),
    }
}

pub fn prepare(
    kind: &str,
    encoding: PayloadEncoding,
    input: &str,
    code: u16,
) -> Result<WebSocketPayload, String> {
    let allowed = match kind {
        "Text" => encoding != PayloadEncoding::Hex,
        "Binary" | "Ping" | "Pong" => encoding == PayloadEncoding::Hex,
        "Close" => encoding == PayloadEncoding::Text,
        _ => return Err("Unsupported WebSocket frame type".into()),
    };
    if !allowed {
        return Err("Choose Text/JSON for Text frames, Hex for binary/control payloads, or Text for Close reasons".into());
    }
    let bytes = payloads::prepare(encoding, input)?;
    match kind {
        "Text" => Ok(WebSocketPayload::Text {
            content: input.into(),
        }),
        "Binary" => Ok(WebSocketPayload::Binary { bytes }),
        "Ping" | "Pong" if bytes.len() > 125 => Err("Control payload exceeds 125 B".into()),
        "Ping" => Ok(WebSocketPayload::Ping { bytes }),
        "Pong" => Ok(WebSocketPayload::Pong { bytes }),
        "Close" if bytes.len() > 123 => Err("Close reason exceeds 123 B".into()),
        "Close" if !(matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)) => {
            Err("Invalid WebSocket Close code".into())
        }
        "Close" => Ok(WebSocketPayload::Close {
            code,
            reason: input.into(),
        }),
        _ => unreachable!(),
    }
}

pub fn hydrate(definition: &WebSocketDefinition) -> (PayloadEncoding, String) {
    let kind = frame(&definition.payload);
    let encoding = match kind {
        "Text"
            if definition.payload_encoding == PayloadEncoding::Json
                && payloads::file_input(
                    PayloadEncoding::Json,
                    bytes(&definition.payload).to_vec(),
                )
                .is_ok() =>
        {
            PayloadEncoding::Json
        }
        "Text" | "Close" => PayloadEncoding::Text,
        _ => PayloadEncoding::Hex,
    };
    let input = if encoding == PayloadEncoding::Hex {
        use crate::sockets::{SocketEncoding, SocketEncodingExt};
        SocketEncoding::Hex.display(bytes(&definition.payload))
    } else {
        // Text frames and Close reasons are domain Strings, never lossy byte conversions.
        match &definition.payload {
            WebSocketPayload::Text { content } => content.clone(),
            WebSocketPayload::Close { reason, .. } => reason.clone(),
            _ => unreachable!(),
        }
    };
    (encoding, input)
}

pub fn transport(payload: WebSocketPayload) -> WebSocketMessage {
    match payload {
        WebSocketPayload::Text { content } => WebSocketMessage::Text(content),
        WebSocketPayload::Binary { bytes } => WebSocketMessage::Binary(bytes),
        WebSocketPayload::Ping { bytes } => WebSocketMessage::Ping(bytes),
        WebSocketPayload::Pong { bytes } => WebSocketMessage::Pong(bytes),
        WebSocketPayload::Close { code, reason } => WebSocketMessage::Close { code, reason },
    }
}
