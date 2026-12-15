pub use rustman_domain::ExecutionId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProtocolKind {
    Http,
    WebSocket,
    Graphql,
    Sse,
    SocketIo,
    Mqtt,
    Serial,
    Tcp,
    Udp,
    ModbusTcp,
    ModbusRtu,
    OpcUa,
}

impl ProtocolKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::WebSocket => "WebSocket",
            Self::Graphql => "GraphQL",
            Self::Sse => "SSE",
            Self::SocketIo => "Socket.IO",
            Self::Mqtt => "MQTT",
            Self::Serial => "Serial",
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
            Self::ModbusTcp => "Modbus TCP",
            Self::ModbusRtu => "Modbus RTU",
            Self::OpcUa => "OPC UA",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(value: impl Into<String>) -> Result<Self, ProtocolError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(ProtocolError::InvalidConfiguration(
                "Session id cannot be empty".to_string(),
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub use rustman_domain::request::{HttpMethod, MqttQos};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpConnectionConfig {
    #[serde(default)]
    pub tls: Option<crate::TlsClientConfig>,
    pub follow_redirects: bool,
    pub timeout_ms: u32,
    pub store_received_cookies: bool,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub accept_invalid_certificates: bool,
    pub accept_invalid_hostnames: bool,
    pub max_response_bytes: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSocketConnectionConfig {
    #[serde(default)]
    pub security: crate::HttpSecurityConfig,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub subprotocols: Vec<String>,
    pub timeout_ms: u32,
    pub accept_invalid_certificates: bool,
    pub accept_invalid_hostnames: bool,
    pub max_message_bytes: u64,
}

impl std::fmt::Debug for WebSocketConnectionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebSocketConnectionConfig").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebSocketMessage {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close { code: u16, reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HttpBodyPayload {
    Bytes(Vec<u8>),
    Multipart(Vec<HttpMultipartPart>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpMultipartPart {
    pub name: String,
    pub file_name: Option<String>,
    pub media_type: Option<String>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttLastWillConfig {
    pub topic: String,
    pub payload: Vec<u8>,
    pub qos: MqttQos,
    pub retain: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttConnectionConfig {
    pub tls: Option<crate::TlsClientConfig>,
    pub url: String,
    pub client_id: String,
    pub username: String,
    pub password: String,
    pub keep_alive_secs: u64,
    pub clean_session: bool,
    pub last_will: Option<MqttLastWillConfig>,
}

impl std::fmt::Debug for MqttConnectionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttConnectionConfig").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseConnectionConfig {
    #[serde(default)]
    pub security: crate::HttpSecurityConfig,
    pub url: String,
    pub event_type: String,
    pub headers: Vec<(String, String)>,
}

impl std::fmt::Debug for SseConnectionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SseConnectionConfig")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphqlConnectionConfig {
    #[serde(default)]
    pub connection_init: Option<serde_json::Value>,
    #[serde(default)]
    pub security: crate::HttpSecurityConfig,
    pub operation_timeout_ms: u64,
    pub url: String,
    pub headers: Vec<(String, String)>,
}

impl std::fmt::Debug for GraphqlConnectionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphqlConnectionConfig").field("operation_timeout_ms", &self.operation_timeout_ms).finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocketIoConnectionConfig {
    #[serde(default)]
    pub security: crate::HttpSecurityConfig,
    pub url: String,
    pub path: String,
    pub auth: Option<serde_json::Value>,
    pub headers: Vec<(String, String)>,
}

impl std::fmt::Debug for SocketIoConnectionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocketIoConnectionConfig").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProtocolConfig {
    Http(HttpConnectionConfig),
    WebSocket(WebSocketConnectionConfig),
    Graphql(GraphqlConnectionConfig),
    Sse(SseConnectionConfig),
    SocketIo(SocketIoConnectionConfig),
    Mqtt(MqttConnectionConfig),
    Serial(crate::SerialConnectionConfig),
    Tcp(crate::TcpConnectionConfig),
    TcpTls { socket: crate::TcpConnectionConfig, tls: Option<crate::TlsClientConfig> },
    Udp(crate::UdpConnectionConfig),
}

impl ProtocolConfig {
    pub const fn kind(&self) -> ProtocolKind {
        match self {
            Self::Http(_) => ProtocolKind::Http,
            Self::WebSocket(_) => ProtocolKind::WebSocket,
            Self::Graphql(_) => ProtocolKind::Graphql,
            Self::Sse(_) => ProtocolKind::Sse,
            Self::SocketIo(_) => ProtocolKind::SocketIo,
            Self::Mqtt(_) => ProtocolKind::Mqtt,
            Self::Serial(_) => ProtocolKind::Serial,
            Self::Tcp(_) | Self::TcpTls { .. } => ProtocolKind::Tcp,
            Self::Udp(_) => ProtocolKind::Udp,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProtocolOperation {
    SerialSend { payload: Vec<u8> },
    TcpSend {
        payload: Vec<u8>,
    },
    UdpSend {
        destination: String,
        payload: Vec<u8>,
    },
    HttpRequest {
        method: HttpMethod,
        url: String,
        headers: Vec<(String, String)>,
        body: HttpBodyPayload,
    },
    WebSocketSend {
        message: WebSocketMessage,
    },
    GraphqlQuery {
        connection: Option<GraphqlConnectionConfig>,
        query: String,
        variables: serde_json::Value,
        operation_name: Option<String>,
        headers: Vec<(String, String)>,
    },
    GraphqlSubscription {
        connection: Option<GraphqlConnectionConfig>,
        query: String,
        variables: serde_json::Value,
        operation_name: Option<String>,
        headers: Vec<(String, String)>,
    },
    SocketIoEmit {
        event: String,
        payload: serde_json::Value,
    },
    SocketIoEmitWithAck {
        event: String,
        payload: serde_json::Value,
        timeout_ms: u64,
    },
    SocketIoEmitBinary {
        event: String,
        payload: serde_json::Value,
        attachments: Vec<Vec<u8>>,
        ack_timeout_ms: Option<u64>,
    },
    MqttPublish {
        topic: String,
        payload: Vec<u8>,
        qos: MqttQos,
        retain: bool,
    },
    MqttSubscribe {
        topic: String,
        qos: MqttQos,
    },
    MqttUnsubscribe {
        topic: String,
    },
}

impl ProtocolOperation {
    pub const fn kind(&self) -> ProtocolKind {
        match self {
            Self::SerialSend { .. } => ProtocolKind::Serial,
            Self::TcpSend { .. } => ProtocolKind::Tcp,
            Self::UdpSend { .. } => ProtocolKind::Udp,
            Self::HttpRequest { .. } => ProtocolKind::Http,
            Self::WebSocketSend { .. } => ProtocolKind::WebSocket,
            Self::GraphqlQuery { .. } | Self::GraphqlSubscription { .. } => ProtocolKind::Graphql,
            Self::SocketIoEmit { .. } | Self::SocketIoEmitWithAck { .. } | Self::SocketIoEmitBinary { .. } => ProtocolKind::SocketIo,
            Self::MqttPublish { .. }
            | Self::MqttSubscribe { .. }
            | Self::MqttUnsubscribe { .. } => ProtocolKind::Mqtt,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolCommand {
    Connect {
        session_id: SessionId,
        config: ProtocolConfig,
    },
    Disconnect {
        session_id: SessionId,
    },
    Execute {
        session_id: SessionId,
        execution_id: ExecutionId,
        operation: ProtocolOperation,
    },
    CancelOperation {
        session_id: SessionId,
        execution_id: ExecutionId,
    },
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Reconnecting,
    Disconnecting,
    Disconnected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolEvent {
    MqttConfirmed {
        session_id: SessionId,
        action: crate::MqttAction,
        topic: String,
        confirmation: crate::MqttConfirmation,
    },
    MqttMessageReceived {
        session_id: SessionId,
        topic: String,
        payload: Vec<u8>,
        metadata: crate::MqttMessageMetadata,
    },
    ExecutionEvent {
        execution_id: ExecutionId,
        event: Box<ProtocolEvent>,
    },
    ExecutionFinished {
        session_id: SessionId,
        kind: ProtocolKind,
        execution_id: ExecutionId,
        outcome: ExecutionOutcome,
    },
    ConnectionStateChanged {
        session_id: SessionId,
        kind: ProtocolKind,
        state: ConnectionState,
    },
    MessageReceived {
        session_id: SessionId,
        kind: ProtocolKind,
        destination: String,
        payload: Vec<u8>,
    },
    /// Socket.IO application data as exposed by the upstream decoder, not wire frames.
    SocketIoMessageReceived {
        session_id: SessionId,
        kind: ProtocolKind,
        destination: String,
        payload: Vec<u8>,
        original_json: Vec<u8>,
        attachments: Vec<Vec<u8>>,
    },
    ResponseReceived {
        session_id: SessionId,
        kind: ProtocolKind,
        status_code: u16,
        status_text: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        duration_ms: u32,
    },
    SchemaReceived {
        session_id: SessionId,
        kind: ProtocolKind,
        schema: serde_json::Value,
    },
    OperationQueued {
        session_id: SessionId,
        kind: ProtocolKind,
        description: String,
    },
    OperationCompleted {
        session_id: SessionId,
        kind: ProtocolKind,
        description: String,
    },
    Error {
        session_id: Option<SessionId>,
        kind: Option<ProtocolKind>,
        message: String,
        affects_connection: bool,
        will_retry: bool,
    },
}

impl ProtocolEvent {
    pub fn execution_id(&self) -> Option<ExecutionId> {
        match self {
            Self::ExecutionEvent { execution_id, .. }
            | Self::ExecutionFinished { execution_id, .. } => Some(*execution_id),
            _ => None,
        }
    }

    pub fn into_payload(self) -> Self {
        match self {
            Self::ExecutionEvent { event, .. } => *event,
            event => event,
        }
    }

    pub fn session_id_mut(&mut self) -> Option<&mut SessionId> {
        match self {
            Self::ExecutionEvent { event, .. } => event.session_id_mut(),
            Self::ExecutionFinished { session_id, .. } => Some(session_id),
            Self::ConnectionStateChanged { session_id, .. }
            | Self::MqttConfirmed { session_id, .. }
            | Self::MqttMessageReceived { session_id, .. }
            | Self::MessageReceived { session_id, .. }
            | Self::SocketIoMessageReceived { session_id, .. }
            | Self::ResponseReceived { session_id, .. }
            | Self::SchemaReceived { session_id, .. }
            | Self::OperationQueued { session_id, .. }
            | Self::OperationCompleted { session_id, .. } => Some(session_id),
            Self::Error { session_id, .. } => session_id.as_mut(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionOutcome {
    /// The adapter finished its operation, not necessarily a remote application acknowledgment.
    Completed,
    Canceled,
    Failed(String),
}

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("Invalid protocol configuration: {0}")]
    InvalidConfiguration(String),
    #[error("No adapter registered for {0}")]
    UnsupportedProtocol(&'static str),
    #[error("Protocol session not found: {0}")]
    SessionNotFound(String),
    #[error("Protocol session already exists: {0}")]
    SessionAlreadyExists(String),
    #[error("Protocol transport error: {0}")]
    Transport(String),
    #[error("Protocol runtime command queue is full")]
    RuntimeBusy,
    #[error("Protocol runtime is not available")]
    RuntimeUnavailable,
}

impl ProtocolError {
    pub fn user_message(&self) -> String {
        match self {
            Self::InvalidConfiguration(message) | Self::Transport(message) => message.clone(),
            _ => self.to_string(),
        }
    }
}
