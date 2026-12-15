pub use rustman_domain::request::serial::{FlowControl, Parity, SerialConfig};
use serde::{Deserialize, Serialize};
pub const MAX_SERIAL_SEND_BYTES: usize = 64 * 1024;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialConnectionConfig {
    pub port: SerialConfig,
    pub timeout_ms: u32,
}
impl SerialConnectionConfig {
    pub fn validate(&self) -> Result<(), crate::ProtocolError> {
        self.port
            .validate()
            .map_err(crate::ProtocolError::InvalidConfiguration)?;
        crate::validate_socket_timeout(self.timeout_ms)
    }
}
