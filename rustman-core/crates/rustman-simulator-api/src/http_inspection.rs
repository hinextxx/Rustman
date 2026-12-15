//! Session-only inspection contracts; never part of a saved service profile.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum HttpInspectionAction {
    Snapshot,
    Clear,
    SetBodyCapture(bool),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HttpRequestObservation {
    pub sequence: u64,
    pub received_unix_ms: u64,
    pub method: String,
    pub path: String,
    pub query_omitted: bool,
    pub headers: Vec<(String, String)>,
    pub metadata_truncated: bool,
    pub prepared_status: u16,
    pub duration_ms: u64,
    pub observed_body_bytes: u64,
    /// Hex of the observed prefix only, not proof the handler consumed the full body.
    pub body_prefix_hex: Option<String>,
    pub body_truncated: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct HttpInspectionSnapshot {
    pub body_capture: bool,
    pub observations: Vec<HttpRequestObservation>,
    pub evicted: u64,
    pub skipped: u64,
}
