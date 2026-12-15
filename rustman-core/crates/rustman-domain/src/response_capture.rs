//! Explicit retained response snapshots, independent of saved request definitions.
use crate::{CaptureId, WorkspaceId};
use serde::{Deserialize, Serialize};

pub const MAX_BODY_BYTES: usize = 1024 * 1024;
pub const MAX_HEADER_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureSource {
    HttpRetainedResult,
    GraphqlRetainedText,
}

impl CaptureSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::HttpRetainedResult => "HTTP retained result (may include script edits)",
            Self::GraphqlRetainedText => "GraphQL retained UTF-8 response or message",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureMetadata {
    pub id: CaptureId,
    pub workspace: WorkspaceId,
    pub name: String,
    pub captured_at_ms: u64,
    pub source: CaptureSource,
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ResponseCapture {
    pub metadata: CaptureMetadata,
    pub body: Vec<u8>,
}

impl ResponseCapture {
    pub fn validate(&self) -> Result<(), &'static str> {
        let m = &self.metadata;
        if m.name.trim().is_empty() || m.name.len() > 128 || m.name.chars().any(char::is_control) {
            return Err("Capture names require 1-128 bytes without control characters");
        }
        if !(100..=599).contains(&m.status)
            || m.captured_at_ms == 0
            || m.captured_at_ms > i64::MAX as u64
        {
            return Err("A capture requires an observed HTTP status and valid capture timestamp");
        }
        if self.body.len() > MAX_BODY_BYTES {
            return Err("Capture bodies are limited to 1 MiB; no partial capture is saved");
        }
        if m.headers.len() > 256
            || m.headers
                .iter()
                .map(|(name, value)| name.len().saturating_add(value.len()))
                .sum::<usize>()
                > MAX_HEADER_BYTES
        {
            return Err("Capture headers are limited to 256 entries and 64 KiB");
        }
        if m.source == CaptureSource::GraphqlRetainedText
            && std::str::from_utf8(&self.body).is_err()
        {
            return Err("GraphQL capture requires complete retained UTF-8 text");
        }
        Ok(())
    }
}

impl std::fmt::Debug for ResponseCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResponseCapture")
            .field("id", &self.metadata.id)
            .field("bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}
