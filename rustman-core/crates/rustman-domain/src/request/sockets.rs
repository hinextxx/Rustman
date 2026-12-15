//! Raw socket editor input, not a live connection or resolved payload.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocketEncoding {
    #[default]
    Text,
    Hex,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SocketDraft {
    pub tls_profile: Option<crate::tls::TlsProfileRef>,
    pub address: String,
    pub bind: String,
    pub timeout_ms: String,
    pub payload: String,
    pub encoding: SocketEncoding,
}

impl Default for SocketDraft {
    fn default() -> Self {
        Self {
            tls_profile: None,
            address: String::new(),
            bind: "127.0.0.1:0".into(),
            timeout_ms: "5000".into(),
            payload: String::new(),
            encoding: SocketEncoding::Text,
        }
    }
}

impl SocketDraft {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}
