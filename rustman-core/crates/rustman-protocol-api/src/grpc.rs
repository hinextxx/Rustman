//! Bounded dynamic gRPC contracts; no tonic or protobuf types cross this port.
use crate::{HttpSecurityConfig, ProtocolError};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

pub const MAX_GRPC_MESSAGE_BYTES: usize = 256 * 1024;
pub const MAX_GRPC_SCHEMA_BYTES: usize = 256 * 1024;
pub const MAX_GRPC_FILES: usize = 64;
pub const MAX_GRPC_METHODS: usize = 512;
pub const GRPC_QUEUE_CAPACITY: usize = 8;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrpcSchema {
    pub descriptors: Vec<u8>,
    pub methods: Vec<GrpcMethod>,
}
impl std::fmt::Debug for GrpcSchema {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcSchema")
            .field("methods", &self.methods.len())
            .finish_non_exhaustive()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrpcMethod {
    pub path: String,
    pub client_streaming: bool,
    pub server_streaming: bool,
}
/// Bounded descriptor projection for native inspection; no protobuf types escape.
#[derive(Clone, Debug, Default)]
pub struct GrpcMethodDetails {
    pub input_type: String,
    pub output_type: String,
    pub fields: Vec<GrpcField>,
    pub truncated: bool,
}
#[derive(Clone, Debug)]
pub struct GrpcField {
    pub response: bool,
    pub path: String,
    pub field_type: String,
    pub cardinality: String,
}
impl GrpcMethod {
    pub fn label(&self) -> &'static str {
        match (self.client_streaming, self.server_streaming) {
            (false, false) => "Unary",
            (false, true) => "Server stream",
            (true, false) => "Client stream",
            (true, true) => "Bidirectional stream",
        }
    }
}
#[derive(Clone)]
pub struct GrpcConnection {
    pub endpoint: String,
    pub metadata: Vec<(String, String)>,
    pub timeout_ms: u64,
    pub security: HttpSecurityConfig,
}
impl std::fmt::Debug for GrpcConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcConnection")
            .field("timeout_ms", &self.timeout_ms)
            .finish_non_exhaustive()
    }
}
#[derive(Clone)]
pub struct ProtoSource {
    pub name: String,
    pub content: String,
}
#[derive(Clone)]
pub enum GrpcEvent {
    Headers(Vec<(String, String)>),
    Message(String),
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct GrpcOutcome {
    pub code: i32,
    pub message: String,
    pub trailers: Vec<(String, String)>,
}
impl std::fmt::Debug for GrpcOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcOutcome")
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

/// Completion is independent of the data queue, so a slow consumer cannot block cancellation.
pub struct GrpcCall {
    pub input: Option<mpsc::Sender<String>>,
    pub events: mpsc::Receiver<GrpcEvent>,
    pub outcome: watch::Receiver<Option<GrpcOutcome>>,
    pub cancellation: CancellationToken,
}
impl GrpcCall {
    pub fn finish_sending(&mut self) {
        self.input.take();
    }
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
}
impl Drop for GrpcCall {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

#[async_trait]
pub trait GrpcTransport: Send + Sync {
    async fn shutdown(&self) -> Result<(), ProtocolError> {
        Err(ProtocolError::RuntimeUnavailable)
    }
    async fn discover(&self, connection: GrpcConnection) -> Result<GrpcSchema, ProtocolError>;
    async fn import(&self, files: Vec<ProtoSource>) -> Result<GrpcSchema, ProtocolError>;
    fn inspect(&self, descriptors: &[u8]) -> Result<GrpcSchema, ProtocolError>;
    fn describe(
        &self,
        schema: &GrpcSchema,
        method: &str,
    ) -> Result<GrpcMethodDetails, ProtocolError>;
    fn template(&self, schema: &GrpcSchema, method: &str) -> Result<String, ProtocolError>;
    fn validate_message(
        &self,
        schema: &GrpcSchema,
        method: &str,
        json: &str,
    ) -> Result<(), ProtocolError>;
    fn start(
        &self,
        connection: GrpcConnection,
        schema: GrpcSchema,
        method: String,
        initial: String,
    ) -> Result<GrpcCall, ProtocolError>;
}
