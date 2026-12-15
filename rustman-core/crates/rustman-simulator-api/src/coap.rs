use crate::SimulatorError;
use serde::{Deserialize, Serialize};

pub const COAP_RESOURCE_LIMIT: usize = 32;
pub const COAP_BODY_LIMIT: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoapResource {
    pub path: String,
    pub payload: String,
    pub content_format: u16,
    pub writable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoapServerConfig {
    pub resources: Vec<CoapResource>,
}

impl Default for CoapServerConfig {
    fn default() -> Self {
        Self {
            resources: vec![CoapResource {
                path: "hello".into(),
                payload: "Hello from Rustman".into(),
                content_format: 0,
                writable: true,
            }],
        }
    }
}

impl CoapServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        let mut paths = std::collections::BTreeSet::new();
        if self.resources.len() > COAP_RESOURCE_LIMIT {
            return Err(SimulatorError::InvalidConfiguration(
                "CoAP supports at most 32 resources".into(),
            ));
        }
        for resource in &self.resources {
            if resource.path.is_empty()
                || resource.path.len() > 256
                || resource.path.starts_with('/')
                || resource.path.ends_with('/')
                || resource.path.chars().any(char::is_control)
                || resource
                    .path
                    .split('/')
                    .any(|part| part.is_empty() || matches!(part, "." | ".."))
                || resource.path.contains(['?', '#'])
                || !paths.insert(&resource.path)
                || resource.payload.len() > COAP_BODY_LIMIT
            {
                return Err(SimulatorError::InvalidConfiguration("CoAP resources require unique relative paths (256 bytes) and payloads up to 64 KiB".into()));
            }
        }
        Ok(())
    }
}
