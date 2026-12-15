//! Authoring policy produces resolved, bounded service events without execution.
use crate::{domain::request::{BinaryAttachment, WebSocketPayload}, payloads::{self, PayloadEncoding}, simulator::*, websocket_payload};

pub fn websocket(frame: &str, encoding: PayloadEncoding, input: &str) -> Result<LiveServiceEvent, String> {
    let payload = match websocket_payload::prepare(frame, encoding, input, 1000)? {
        WebSocketPayload::Text { content } => WebSocketServicePayload::Text { content },
        WebSocketPayload::Binary { bytes } => WebSocketServicePayload::Binary { bytes },
        _ => return Err("Service events support Text and Binary frames only".into()),
    };
    let event = LiveServiceEvent::WebSocket { payload };
    event.validate(SimulatorKind::WebSocket).map_err(|error| error.to_string())?;
    Ok(event)
}

pub fn sse(message: String, event: String, id: String) -> Result<LiveServiceEvent, String> {
    let event = LiveServiceEvent::Sse { message, event, id };
    event.validate(SimulatorKind::Sse).map_err(|error| error.to_string())?;
    Ok(event)
}

pub fn socketio(message: String, name: String, attachments: &[BinaryAttachment]) -> Result<LiveServiceEvent, String> {
    if message.len() > MAX_LIVE_MESSAGE_BYTES { return Err("Service JSON exceeds 16 KiB".into()); }
    payloads::socketio_message(PayloadEncoding::Json, &message)?;
    payloads::validate_attachments(attachments)?;
    let event = LiveServiceEvent::SocketIo { message, event: name,
        attachments: attachments.iter().map(|a| a.bytes.clone()).collect() };
    event.validate(SimulatorKind::SocketIo).map_err(|error| error.to_string())?;
    Ok(event)
}
