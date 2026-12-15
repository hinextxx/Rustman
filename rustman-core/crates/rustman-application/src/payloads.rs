//! Bounded application payload preparation; transports receive only resolved bytes.
use crate::sockets::{SocketEncoding, SocketEncodingExt};
pub use rustman_domain::request::PayloadEncoding;
use std::{fs::File, io::Read, path::Path};

pub const MAX_PAYLOAD_BYTES: usize = 256 * 1024;
pub const MAX_PAYLOAD_INPUT_BYTES: usize = MAX_PAYLOAD_BYTES * 3;

/// Draft feedback is advisory; execution still resolves and validates its own input.
pub fn authoring_status(encoding: PayloadEncoding, input: &str, limit: usize) -> String {
    if input.trim().is_empty() && encoding == PayloadEncoding::Json {
        return "Enter JSON payload".into();
    }
    match prepare(encoding, input) {
        Ok(bytes) if bytes.len() > limit => format!("Payload exceeds {limit} B"),
        Ok(bytes) if bytes.is_empty() => "Empty payload (0 B)".into(),
        Ok(bytes) => format!("{} B", bytes.len()),
        Err(error) => error,
    }
}

pub fn socketio_message(
    encoding: PayloadEncoding,
    input: &str,
) -> Result<serde_json::Value, String> {
    if encoding == PayloadEncoding::Hex {
        return Err("Use attachments for Socket.IO binary data".into());
    }
    prepare(encoding, input)?;
    match encoding {
        PayloadEncoding::Json => serde_json::from_str(input).map_err(|error| error.to_string()),
        _ => Ok(serde_json::Value::String(input.into())),
    }
}

pub fn validate_attachments(
    attachments: &[rustman_domain::request::BinaryAttachment],
) -> Result<(), String> {
    use rustman_domain::request::{MAX_BINARY_ATTACHMENT_BYTES, MAX_BINARY_ATTACHMENTS};
    if attachments.len() > MAX_BINARY_ATTACHMENTS
        || attachments
            .iter()
            .any(|a| a.name.is_empty() || a.name.len() > 255)
        || attachments
            .iter()
            .try_fold(0usize, |sum, a| sum.checked_add(a.bytes.len()))
            .is_none_or(|sum| sum > MAX_BINARY_ATTACHMENT_BYTES)
    {
        return Err("Choose at most 8 named attachments totaling at most 256 KiB".into());
    }
    Ok(())
}

pub fn prepare(encoding: PayloadEncoding, input: &str) -> Result<Vec<u8>, String> {
    if input.len() > MAX_PAYLOAD_INPUT_BYTES {
        return Err("Payload input exceeds 768 KiB".into());
    }
    let bytes = match encoding {
        PayloadEncoding::Json => {
            serde_json::from_str::<serde_json::Value>(input)
                .map_err(|error| format!("Invalid JSON payload: {error}"))?;
            input.as_bytes().to_vec()
        }
        PayloadEncoding::Text => input.as_bytes().to_vec(),
        PayloadEncoding::Hex => SocketEncoding::Hex
            .decode(input)
            .map_err(|error| error.to_string())?,
    };
    if bytes.len() > MAX_PAYLOAD_BYTES {
        return Err("Payload exceeds 256 KiB".into());
    }
    Ok(bytes)
}

pub fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    read_file_with_limit(path, MAX_PAYLOAD_BYTES)
}

pub fn read_file_with_limit(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    if limit == 0 || limit > MAX_PAYLOAD_BYTES {
        return Err("Payload file limit must be between 1 B and 256 KiB".into());
    }
    // Reject special files before opening, then recheck the opened file and bound
    // the actual read too: size metadata alone does not protect against growth.
    let metadata = std::fs::metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("Choose a regular payload file".into());
    }
    let file = File::open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(format!("Payload files must be regular files of at most {} KiB", limit / 1024));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err(format!("Payload file exceeds {} KiB", limit / 1024));
    }
    Ok(bytes)
}

pub fn file_input(encoding: PayloadEncoding, bytes: Vec<u8>) -> Result<String, String> {
    let input = if encoding == PayloadEncoding::Hex {
        SocketEncoding::Hex.display(&bytes)
    } else {
        String::from_utf8(bytes)
            .map_err(|_| "Payload file is not UTF-8; load it as binary data instead".to_string())?
    };
    prepare(encoding, &input)?;
    Ok(input)
}
