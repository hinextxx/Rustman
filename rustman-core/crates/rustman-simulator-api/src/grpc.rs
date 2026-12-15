use crate::{HttpServerTlsFiles, SimulatorError};
use serde::{Deserialize, Serialize};
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GrpcServerConfig {
    pub custom: Option<Box<GrpcCustomConfig>>,
    pub delay_ms: u64,
    pub status_code: u32,
    pub stream_count: u32,
    pub interval_ms: u64,
    pub response_prefix: String,
    pub required_authorization: String,
    pub tls: Option<HttpServerTlsFiles>,
}
impl Default for GrpcServerConfig {
    fn default() -> Self {
        Self {
            custom: None,
            delay_ms: 0,
            status_code: 0,
            stream_count: 3,
            interval_ms: 100,
            response_prefix: String::new(),
            required_authorization: String::new(),
            tls: None,
        }
    }
}
impl GrpcServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        if let Some(unary) = &self.custom { unary.validate()?; }
        if self.delay_ms > 30_000
            || self.status_code > 16
            || !(1..=100).contains(&self.stream_count)
            || !(10..=10_000).contains(&self.interval_ms)
            || self.response_prefix.len() > 4096
            || self.required_authorization.len() > 4096
            || !self
                .required_authorization
                .bytes()
                .all(|b| (32..=126).contains(&b))
        {
            return Err(SimulatorError::InvalidConfiguration("gRPC fixture requires delay <=30000 ms, status 0..16, count 1..100, interval 10..10000 ms and prefix <=4096 bytes".into()));
        }
        if let Some(tls) = &self.tls {
            tls.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrpcCustomConfig {
    pub descriptors: Vec<u8>,
    pub method: String,
    pub response: GrpcCustomResponse,
    pub metadata: Vec<(String, String)>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum GrpcCustomResponse {
    Unary { json: String },
    ServerStream { messages: Vec<String>, interval_ms: u64, terminal_status: u32 },
}
impl GrpcCustomResponse {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        let valid = match self {
            Self::Unary { json } => json.len() <= 64 * 1024,
            Self::ServerStream { messages, interval_ms, terminal_status } =>
                (1..=32).contains(&messages.len()) && (10..=10_000).contains(interval_ms)
                && *terminal_status <= 16 && *interval_ms * messages.len() as u64 <= 300_000
                && messages.iter().all(|m| m.len() <= 64 * 1024)
                && messages.iter().map(String::len).sum::<usize>() <= 256 * 1024,
        };
        if !valid { return Err(SimulatorError::InvalidConfiguration("Custom response: unary <=64 KiB; server stream 1-32 messages, each <=64 KiB, total <=256 KiB, interval 10-10000 ms, total duration <=300 s, terminal status 0-16".into())); }
        Ok(())
    }
}
impl std::fmt::Debug for GrpcCustomConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcCustomConfig").field("descriptor_bytes", &self.descriptors.len()).finish_non_exhaustive()
    }
}
impl GrpcCustomConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        self.response.validate()?;
        if self.descriptors.is_empty() || self.descriptors.len() > 256 * 1024
            || self.method.len() > 1024 || !self.method.starts_with('/')
            || self.metadata.len() > 16
            || self.metadata.iter().map(|(k,v)| k.len() + v.len()).sum::<usize>() > 4096
        { return Err(SimulatorError::InvalidConfiguration("Custom service requires descriptors <=256 KiB and <=16 metadata entries / 4 KiB".into())); }
        let mut keys = std::collections::BTreeSet::new();
        for (key, value) in &self.metadata {
            if !key.starts_with("x-") || key.ends_with("-bin") || key.len() > 64
                || !key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !value.bytes().all(|b| (32..=126).contains(&b)) || !keys.insert(key)
            { return Err(SimulatorError::InvalidConfiguration("Response metadata requires unique lowercase x-* ASCII keys, no -bin, and printable ASCII values".into())); }
        }
        Ok(())
    }
}

impl std::fmt::Debug for GrpcServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcServerConfig")
            .field("status_code", &self.status_code)
            .field("stream_count", &self.stream_count)
            .finish_non_exhaustive()
    }
}
