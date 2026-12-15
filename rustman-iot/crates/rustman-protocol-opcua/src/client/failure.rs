use opcua::types::StatusCode;
use rustman_iot_runtime::RuntimeError;

/// Only explicit transport statuses qualify for read-only application recovery.
pub(super) fn connection_failure(status: StatusCode) -> RuntimeError {
    match status {
        StatusCode::BadConnectionClosed
        | StatusCode::BadNotConnected
        | StatusCode::BadServerNotConnected
        | StatusCode::BadCommunicationError
        | StatusCode::BadTimeout => RuntimeError::TransientConnection(status.to_string()),
        _ => RuntimeError::Connection(status.to_string()),
    }
}
