//! Saved raw serial input; never a live device handle.
use super::SocketEncoding;
pub use rustman_serial::{FlowControl, Parity, SerialConfig};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SerialDraft {
    pub port: SerialConfig,
    pub timeout_ms: u32,
    pub payload: String,
    pub encoding: SocketEncoding,
}
impl Default for SerialDraft {
    fn default() -> Self {
        Self {
            port: SerialConfig::default(),
            timeout_ms: 5000,
            payload: String::new(),
            encoding: SocketEncoding::Text,
        }
    }
}
