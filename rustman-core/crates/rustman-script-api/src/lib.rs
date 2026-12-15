//! Host-neutral contract for isolated request scripts.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

pub const SCRIPT_WORKER_ARGUMENT: &str = "--rustman-script-worker";
pub const SCRIPT_PROTOCOL_VERSION: u16 = 3;
pub const SCRIPT_WORKER_READY: &[u8; 8] = b"RMSW0003";
pub const MAX_SCRIPT_BYTES: usize = 256 * 1024;
pub const MAX_WORKER_INPUT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_WORKER_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_WORKER_ERROR_BYTES: usize = 4 * 1024;
pub const MAX_SCRIPT_TEST_RESULTS: usize = 256;
pub const MAX_SCRIPT_TEST_RESULT_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptPhase {
    PreRequest,
    PostRequest,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptInput {
    pub phase: ScriptPhase,
    pub source: String,
    pub request: Option<ScriptRequest>,
    pub response: Option<ScriptResponse>,
    pub environment: Option<Vec<ScriptEnvironmentEntry>>,
}

impl std::fmt::Debug for ScriptInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ScriptInput")
            .field("phase", &self.phase)
            .field("source_bytes", &self.source.len())
            .field("has_request", &self.request.is_some())
            .field("has_response", &self.response.is_some())
            .field(
                "environment_entries",
                &self.environment.as_ref().map(Vec::len),
            )
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptOutput {
    pub request: Option<ScriptRequest>,
    pub response: Option<ScriptResponse>,
    pub environment: Option<Vec<ScriptEnvironmentEntry>>,
    pub console: Vec<ScriptConsoleEntry>,
    pub tests: Vec<ScriptTestResult>,
}

impl std::fmt::Debug for ScriptOutput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ScriptOutput")
            .field("has_request", &self.request.is_some())
            .field("has_response", &self.response.is_some())
            .field(
                "environment_entries",
                &self.environment.as_ref().map(Vec::len),
            )
            .field("console_entries", &self.console.len())
            .field("test_results", &self.tests.len())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRequest {
    pub name: String,
    pub method: String,
    pub url: String,
    pub params: Vec<ScriptKeyValue>,
    pub headers: Vec<ScriptKeyValue>,
    pub body: ScriptBody,
    pub auth: ScriptAuthorization,
    pub variables: Vec<ScriptKeyValue>,
    pub settings: ScriptRequestSettings,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptResponse {
    pub status_code: Option<String>,
    pub duration: Option<String>,
    pub body: String,
    pub headers: Vec<ScriptKeyValue>,
    pub cookies: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptKeyValue {
    pub enabled: bool,
    pub key: String,
    pub value: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptEnvironmentEntry {
    pub key: String,
    pub value: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScriptBody {
    None,
    Text {
        content: String,
        media_type: Option<String>,
    },
    File {
        path: String,
    },
    Form {
        rows: Vec<ScriptKeyValue>,
    },
    Multipart {
        parts: Vec<ScriptMultipartPart>,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptMultipartPart {
    pub enabled: bool,
    pub name: String,
    pub value: ScriptPartValue,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScriptPartValue {
    Text {
        content: String,
    },
    File {
        path: String,
        media_type: Option<String>,
    },
    NamedFile {
        path: String,
        file_name: String,
        media_type: Option<String>,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScriptAuthorization {
    None,
    Basic { username: String, password: String },
    Bearer { token: String },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRequestSettings {
    pub use_workspace_proxy: bool,
    pub follow_redirects: bool,
    pub timeout_ms: u32,
    pub store_received_cookies: bool,
    pub pretty_print_response: bool,
    pub accept_invalid_certificates: bool,
    pub accept_invalid_hostnames: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptConsoleEntry {
    pub level: ScriptConsoleLevel,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptConsoleLevel {
    Log,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptTestResult {
    pub name: String,
    pub passed: bool,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerRequest {
    pub version: u16,
    pub input: ScriptInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerResponse {
    pub version: u16,
    pub result: Result<ScriptOutput, ScriptFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptFailure {
    pub kind: ScriptFailureKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptFailureKind {
    InvalidInput,
    Script,
    ResourceLimit,
    Worker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerStage {
    Startup,
    Input,
    Execution,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerFault {
    Io,
    Protocol,
    Exit,
    Limit,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScriptExecutionError {
    #[error("Script worker unavailable; reinstall Rustman or build rustman-script-worker")]
    Unavailable,
    #[error("Script worker {stage:?}: {fault:?}")]
    Lifecycle {
        stage: WorkerStage,
        fault: WorkerFault,
    },
    #[error("Script input is invalid: {0}")]
    InvalidInput(String),
    #[error("Script failed: {0}")]
    Script(String),
    #[error("Script exceeded its resource limit: {0}")]
    ResourceLimit(String),
    #[error("Script execution timed out")]
    TimedOut,
    #[error("Script execution was canceled")]
    Canceled,
    #[error("Script worker failed: {0}")]
    Worker(String),
}

impl ScriptExecutionError {
    pub fn is_timeout(&self) -> bool {
        matches!(
            self,
            Self::TimedOut
                | Self::Lifecycle {
                    fault: WorkerFault::TimedOut,
                    ..
                }
        )
    }
    pub fn safe_message(&self) -> &'static str {
        match self {
            Self::Unavailable => "Script worker unavailable; reinstall Rustman or build rustman-script-worker",
            Self::Lifecycle {
                stage: WorkerStage::Startup,
                fault: WorkerFault::TimedOut,
            } => "Script worker startup timed out",
            Self::Lifecycle {
                stage: WorkerStage::Startup,
                ..
            } => "Script worker startup failed",
            Self::Lifecycle {
                stage: WorkerStage::Input,
                fault: WorkerFault::TimedOut,
            } => "Script worker input delivery timed out",
            Self::Lifecycle {
                stage: WorkerStage::Input,
                ..
            } => "Script worker input delivery failed",
            Self::Lifecycle {
                fault: WorkerFault::TimedOut,
                ..
            }
            | Self::TimedOut => "Script worker execution timed out",
            Self::Lifecycle {
                fault: WorkerFault::Limit,
                ..
            }
            | Self::ResourceLimit(_) => "Script worker resource limit exceeded",
            Self::Lifecycle { .. } | Self::Worker(_) => "Script worker response failed",
            Self::Script(_) => "Script evaluation failed",
            Self::InvalidInput(_) => "Invalid script input",
            Self::Canceled => "Script canceled",
        }
    }
}

impl From<ScriptFailure> for ScriptExecutionError {
    fn from(failure: ScriptFailure) -> Self {
        match failure.kind {
            ScriptFailureKind::InvalidInput => Self::InvalidInput(failure.message),
            ScriptFailureKind::Script => Self::Script(failure.message),
            ScriptFailureKind::ResourceLimit => Self::ResourceLimit(failure.message),
            ScriptFailureKind::Worker => Self::Worker(failure.message),
        }
    }
}

#[async_trait]
pub trait ScriptExecutor: Send + Sync {
    async fn execute(
        &self,
        input: ScriptInput,
        cancellation: CancellationToken,
    ) -> Result<ScriptOutput, ScriptExecutionError>;
}
