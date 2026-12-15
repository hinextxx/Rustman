//! Serial byte policy uses the same Text/Hex codec as TCP and UDP.
use crate::sockets::SocketEncodingExt;
pub use rustman_domain::request::serial::*;
use rustman_protocol_api::*;
pub fn serial_connection(draft: &SerialDraft) -> Result<ProtocolConfig, ProtocolError> {
    let config = SerialConnectionConfig {
        port: draft.port.clone(),
        timeout_ms: draft.timeout_ms,
    };
    config.validate()?;
    Ok(ProtocolConfig::Serial(config))
}
pub fn serial_operation(draft: &SerialDraft) -> Result<ProtocolOperation, ProtocolError> {
    if draft.payload.len() > MAX_SERIAL_SEND_BYTES * 4 {
        return Err(ProtocolError::InvalidConfiguration(
            "Serial input exceeds the 64 KiB send limit".into(),
        ));
    }
    let payload = draft.encoding.decode(&draft.payload)?;
    if payload.is_empty() || payload.len() > MAX_SERIAL_SEND_BYTES {
        return Err(ProtocolError::InvalidConfiguration(
            "Serial sends require 1-65536 bytes".into(),
        ));
    }
    Ok(ProtocolOperation::SerialSend { payload })
}
