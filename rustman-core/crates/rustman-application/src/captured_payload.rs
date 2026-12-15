//! Deliberate payload reuse; no transport, destination or delivery policy is inferred.
use crate::{domain::request::*, payloads, sockets::SocketEncodingExt};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapturedKind {
    WebSocketText,
    WebSocketBinary,
    Mqtt,
    Tcp,
    Udp,
    Serial,
    SocketIoJson,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapturedPayload {
    pub kind: CapturedKind,
    pub bytes: Vec<u8>,
}
impl std::fmt::Debug for CapturedPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapturedPayload")
            .field("kind", &self.kind)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}
impl CapturedPayload {
    pub fn validate(&self) -> Result<(), String> {
        if self.bytes.len() > payloads::MAX_PAYLOAD_BYTES {
            return Err("Captured payload exceeds 256 KiB".into());
        }
        if self.kind == CapturedKind::WebSocketText && std::str::from_utf8(&self.bytes).is_err() {
            return Err("Captured WebSocket text is not valid UTF-8".into());
        }
        if self.kind == CapturedKind::SocketIoJson {
            let text = std::str::from_utf8(&self.bytes).map_err(|_| "Invalid Socket.IO JSON")?;
            crate::json_inspection::JsonDocument::parse(text).map_err(str::to_string)?;
            let value: serde_json::Value = serde_json::from_str(text).map_err(|_| "Invalid Socket.IO JSON")?;
            fn placeholder(value: &serde_json::Value) -> bool {
                match value {
                    serde_json::Value::Object(fields) => fields.contains_key("_placeholder") || fields.values().any(placeholder),
                    serde_json::Value::Array(items) => items.iter().any(placeholder),
                    _ => false,
                }
            }
            if placeholder(&value) || serde_json::to_vec(&value).map_err(|_| "Invalid Socket.IO JSON")? != self.bytes {
                return Err("Socket.IO reuse requires one canonical JSON argument without attachment placeholders; use copy/export otherwise".into());
            }
        }
        Ok(())
    }
    pub fn belongs_to(&self, protocol: &ProtocolDefinition) -> bool {
        matches!(
            (self.kind, protocol),
            (
                CapturedKind::WebSocketText | CapturedKind::WebSocketBinary,
                ProtocolDefinition::Websocket(_)
            ) | (CapturedKind::Mqtt, ProtocolDefinition::Mqtt(_))
                | (CapturedKind::Tcp, ProtocolDefinition::Tcp(_))
                | (CapturedKind::Udp, ProtocolDefinition::Udp(_))
                | (CapturedKind::Serial, ProtocolDefinition::Serial(_))
                | (CapturedKind::SocketIoJson, ProtocolDefinition::SocketIo(_))
        )
    }
    pub fn from_definition(protocol: &ProtocolDefinition) -> Result<Self, String> {
        let (kind, bytes) = match protocol {
            ProtocolDefinition::Websocket(ws) => match &ws.payload {
                WebSocketPayload::Text { content } => (CapturedKind::WebSocketText, content.as_bytes().to_vec()),
                WebSocketPayload::Binary { bytes } => (CapturedKind::WebSocketBinary, bytes.clone()),
                _ => return Err("Control frames cannot be reused as message examples".into()),
            },
            ProtocolDefinition::Mqtt(mqtt) => (CapturedKind::Mqtt, payloads::prepare(mqtt.publish_encoding, &mqtt.publish.message)?),
            ProtocolDefinition::Tcp(socket) => (CapturedKind::Tcp, socket.encoding.decode(&socket.payload).map_err(|e| e.user_message())?),
            ProtocolDefinition::Udp(socket) => (CapturedKind::Udp, socket.encoding.decode(&socket.payload).map_err(|e| e.user_message())?),
            ProtocolDefinition::Serial(serial) => (CapturedKind::Serial, serial.encoding.decode(&serial.payload).map_err(|e| e.user_message())?),
            ProtocolDefinition::SocketIo(socket) => {
                if socket.message_encoding != PayloadEncoding::Text || !socket.attachments.is_empty() {
                    return Err("Socket.IO examples support JSON with no attachments; select JSON and remove attachments first".into());
                }
                (CapturedKind::SocketIoJson, socket.message.as_bytes().to_vec())
            },
            _ => return Err("Exact payload reuse is supported for WebSocket data frames, MQTT, TCP and UDP only".into()),
        };
        let result = Self { kind, bytes };
        result.validate()?;
        Ok(result)
    }
    pub fn apply(&self, protocol: &mut ProtocolDefinition) -> Result<(), String> {
        self.validate()?;
        if !self.belongs_to(protocol) {
            return Err("Captured payload belongs to another protocol".into());
        }
        match protocol {
            ProtocolDefinition::Websocket(ws) => {
                ws.payload_encoding = if self.kind == CapturedKind::WebSocketText { crate::payloads::PayloadEncoding::Text } else { crate::payloads::PayloadEncoding::Hex };
                ws.payload = if self.kind == CapturedKind::WebSocketText {
                    WebSocketPayload::Text {
                        content: String::from_utf8(self.bytes.clone())
                            .map_err(|_| "Invalid text")?,
                    }
                } else {
                    WebSocketPayload::Binary {
                        bytes: self.bytes.clone(),
                    }
                }
            }
            ProtocolDefinition::Mqtt(mqtt) => {
                mqtt.publish_encoding = PayloadEncoding::Hex;
                mqtt.publish.message = SocketEncoding::Hex.display(&self.bytes);
            }
            ProtocolDefinition::Tcp(socket) | ProtocolDefinition::Udp(socket) => {
                socket.encoding = SocketEncoding::Hex;
                socket.payload = SocketEncoding::Hex.display(&self.bytes);
            }
            ProtocolDefinition::Serial(serial) => {
                serial.encoding = SocketEncoding::Hex;
                serial.payload = SocketEncoding::Hex.display(&self.bytes);
            }
            ProtocolDefinition::SocketIo(socket) => {
                if !socket.attachments.is_empty() { return Err("Remove draft attachments explicitly before JSON replacement".into()); }
                socket.message_encoding = PayloadEncoding::Text;
                socket.message = String::from_utf8(self.bytes.clone()).map_err(|_| "Invalid Socket.IO JSON")?;
            }
            _ => unreachable!("Protocol checked before mutation"),
        }
        Ok(())
    }

    /// The event name is inspected, never copied. Multiple arguments, ACKs and
    /// attachment envelopes have no qualified payload-only mapping.
    pub fn socketio_argument(envelope: &[u8]) -> Result<Self, String> {
        if envelope.len() > 64 * 1024 { return Err("Socket.IO envelope exceeds 64 KiB".into()); }
        let args: Vec<&serde_json::value::RawValue> = serde_json::from_slice(envelope).map_err(|_| "Expected a Socket.IO event array")?;
        if args.len() != 2 || serde_json::from_str::<String>(args[0].get()).is_err() {
            return Err("Only event envelopes with exactly one JSON argument can be reused".into());
        }
        let result = Self { kind: CapturedKind::SocketIoJson, bytes: args[1].get().as_bytes().to_vec() };
        result.validate()?;
        Ok(result)
    }
}
