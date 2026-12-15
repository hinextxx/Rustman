//! Pure-Rust adapters from external API-client formats into native Rustman input.

mod curl;
pub mod catalog;
pub mod har;
mod openapi;
pub mod openapi_catalog;
mod postman;
mod postman_environment;
pub mod review;

pub use curl::parse_curl;
pub use openapi::parse_openapi;
pub use postman::parse_postman_collection;
pub use postman_environment::parse_postman_environment;

use rustman_domain::request::{HttpMethod, RequestDefinition};

pub const DEFAULT_MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_MAX_IMPORT_ENTITIES: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportLimits {
    pub max_depth: u16,
    pub max_entities: usize,
    pub max_input_bytes: usize,
}

impl Default for ImportLimits {
    fn default() -> Self {
        Self {
            max_depth: 31,
            max_entities: DEFAULT_MAX_IMPORT_ENTITIES,
            max_input_bytes: DEFAULT_MAX_IMPORT_BYTES,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportBundle {
    pub root: ImportCollection,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportCollection {
    pub name: String,
    pub requests: Vec<RequestDefinition>,
    pub children: Vec<ImportCollection>,
}

impl ImportCollection {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            requests: Vec::new(),
            children: Vec::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ImportEnvironment {
    pub name: String,
    pub entries: Vec<ImportEnvironmentEntry>,
    pub warnings: Vec<String>,
}

impl std::fmt::Debug for ImportEnvironment {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ImportEnvironment")
            .field("name", &self.name)
            .field("entry_count", &self.entries.len())
            .field("warning_count", &self.warnings.len())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ImportEnvironmentEntry {
    pub key: String,
    pub value: String,
    pub enabled: bool,
}

impl std::fmt::Debug for ImportEnvironmentEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ImportEnvironmentEntry")
            .field("key", &self.key)
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("Import input exceeds the {0}-byte limit")]
    InputTooLarge(usize),
    #[error("Import entity limit exceeded")]
    EntityLimitExceeded,
    #[error("Import collection depth exceeds {0}")]
    DepthLimitExceeded(u16),
    #[error("Invalid import input: {0}")]
    Invalid(String),
    #[error("Unsupported import input: {0}")]
    Unsupported(String),
}

pub(crate) fn check_input(input: &str, limits: ImportLimits) -> Result<(), ImportError> {
    if input.len() > limits.max_input_bytes {
        return Err(ImportError::InputTooLarge(limits.max_input_bytes));
    }
    Ok(())
}

pub(crate) fn import_name(value: &str, fallback: &str) -> String {
    let value = value.trim();
    let value = if value.is_empty() { fallback } else { value };
    let mut end = value.len().min(512);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

pub(crate) fn http_method(value: &str) -> Result<HttpMethod, ImportError> {
    match value.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(HttpMethod::Get),
        "POST" => Ok(HttpMethod::Post),
        "PUT" => Ok(HttpMethod::Put),
        "PATCH" => Ok(HttpMethod::Patch),
        "DELETE" => Ok(HttpMethod::Delete),
        "OPTIONS" => Ok(HttpMethod::Options),
        "HEAD" => Ok(HttpMethod::Head),
        "TRACE" => Ok(HttpMethod::Trace),
        "CONNECT" => Ok(HttpMethod::Connect),
        method => Err(ImportError::Unsupported(format!("HTTP method {method}"))),
    }
}

pub(crate) fn value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Bool(value) => value.to_string(),
        serde_json::Value::Number(value) => value.to_string(),
        value => serde_json::to_string(value).unwrap_or_default(),
    }
}
