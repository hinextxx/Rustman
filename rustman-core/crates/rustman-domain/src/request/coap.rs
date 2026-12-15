//! Saved CoAP input; runtime state never enters persistence.
use serde::{Deserialize, Serialize};
use super::PayloadEncoding;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum CoapMethod {
    #[default]
    Get,
    Post,
    Put,
    Delete,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoapDefinition {
    pub url: String,
    pub method: CoapMethod,
    pub confirmable: bool,
    pub payload: Vec<u8>,
    #[serde(default = "text_encoding")]
    pub payload_encoding: PayloadEncoding,
    pub content_format: Option<u16>,
    pub accept: Option<u16>,
    pub timeout_ms: u64,
}

impl Default for CoapDefinition {
    fn default() -> Self {
        Self {
            url: String::new(),
            method: CoapMethod::Get,
            confirmable: true,
            payload: Vec::new(),
            payload_encoding: PayloadEncoding::Text,
            content_format: None,
            accept: None,
            timeout_ms: 10_000,
        }
    }
}

fn text_encoding() -> PayloadEncoding { PayloadEncoding::Text }
