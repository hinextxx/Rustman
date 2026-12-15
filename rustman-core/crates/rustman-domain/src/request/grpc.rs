//! Saved raw gRPC editor input. Descriptors are self-contained, never file handles.
use super::InputRow;
use serde::{Deserialize, Serialize};
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GrpcDefinition {
    pub endpoint: String,
    pub method: String,
    pub descriptors: Vec<u8>,
    pub message: String,
    pub metadata: Vec<InputRow>,
    pub timeout_ms: u64,
    pub security: crate::authentication::HttpSecurity,
}
impl Default for GrpcDefinition {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            method: String::new(),
            descriptors: Vec::new(),
            message: String::new(),
            metadata: vec![],
            timeout_ms: 30_000,
            security: Default::default(),
        }
    }
}
impl std::fmt::Debug for GrpcDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcDefinition").finish_non_exhaustive()
    }
}
