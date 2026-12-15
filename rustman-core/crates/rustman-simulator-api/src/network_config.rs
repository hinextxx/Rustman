use serde::{Deserialize, Serialize};

use crate::SimulatorError;

fn invalid(message: &str) -> SimulatorError {
    SimulatorError::InvalidConfiguration(message.into())
}

fn text(value: &str, label: &str, limit: usize) -> Result<(), SimulatorError> {
    if value.trim().is_empty() || value.len() > limit || value.chars().any(char::is_control) {
        return Err(invalid(&format!(
            "{label} must contain 1-{limit} bytes without control characters"
        )));
    }
    Ok(())
}

fn stream_limits(count: u32, interval_ms: u64) -> Result<(), SimulatorError> {
    if !(1..=100).contains(&count) || !(10..=10_000).contains(&interval_ms) {
        return Err(invalid(
            "Event count must be 1-100 and interval must be 10-10000 ms",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebSocketServerConfig {
    pub message: String,
    pub count: u32,
    pub interval_ms: u64,
}
impl Default for WebSocketServerConfig {
    fn default() -> Self {
        Self {
            message: "Rustman server event".into(),
            count: 3,
            interval_ms: 100,
        }
    }
}
impl WebSocketServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        text(&self.message, "Push message", 4096)?;
        stream_limits(self.count, self.interval_ms)
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SseServerConfig {
    pub event: String,
    pub message: String,
    pub count: u32,
    pub interval_ms: u64,
    /// Optional local fixture credential, never echoed into traffic.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub required_authorization: String,
}
impl std::fmt::Debug for SseServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SseServerConfig")
            .field("count", &self.count)
            .field(
                "requires_authorization",
                &!self.required_authorization.is_empty(),
            )
            .finish_non_exhaustive()
    }
}
impl Default for SseServerConfig {
    fn default() -> Self {
        Self {
            event: "message".into(),
            message: "Rustman event".into(),
            count: 3,
            interval_ms: 100,
            required_authorization: String::new(),
        }
    }
}
impl SseServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        if !self.required_authorization.is_empty() {
            text(&self.required_authorization, "Required authorization", 4096)?;
            if !self.required_authorization.starts_with("Bearer ")
                && !self.required_authorization.starts_with("Basic ")
            {
                return Err(invalid("Required authorization must use Basic or Bearer"));
            }
        }
        text(&self.event, "Event name", 64)?;
        text(&self.message, "Event message", 4096)?;
        stream_limits(self.count, self.interval_ms)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GraphqlServerConfig {
    pub default_name: String,
    pub error_message: String,
    pub tick_message: String,
    pub initial_counter: i32,
    pub count: u32,
    pub interval_ms: u64,
}
impl Default for GraphqlServerConfig {
    fn default() -> Self {
        Self {
            default_name: "Rustman".into(),
            error_message: "Deterministic Rustman GraphQL error".into(),
            tick_message: "Rustman tick".into(),
            initial_counter: 0,
            count: 3,
            interval_ms: 100,
        }
    }
}
impl GraphqlServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        text(&self.default_name, "Default greeting name", 128)?;
        text(&self.error_message, "GraphQL error message", 1024)?;
        text(&self.tick_message, "GraphQL tick message", 1024)?;
        stream_limits(self.count, self.interval_ms)
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SocketIoServerConfig {
    pub tls: Option<Box<crate::HttpServerTlsFiles>>,
    pub required_api_key: String,
    pub namespace_token: String,
    pub namespace: String,
    pub echo_event: String,
    pub ack_event: String,
}
impl Default for SocketIoServerConfig {
    fn default() -> Self {
        Self {
            tls: None,
            required_api_key: String::new(),
            namespace_token: String::new(),
            namespace: "/rustman".into(),
            echo_event: "echo".into(),
            ack_event: "message-with-ack".into(),
        }
    }
}
impl SocketIoServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        if let Some(tls) = &self.tls {
            tls.validate()?;
        }
        for value in [&self.required_api_key, &self.namespace_token] {
            if !value.is_empty() {
                text(value, "Test credential", 128)?;
            }
        }
        text(&self.namespace, "Namespace", 128)?;
        if !self.namespace.starts_with('/')
            || self
                .namespace
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || "/_-".contains(c)))
        {
            return Err(invalid(
                "Namespace must start with / and contain only ASCII letters, digits, /, _ or -",
            ));
        }
        for event in [&self.echo_event, &self.ack_event] {
            text(event, "Event name", 64)?;
            if [
                "connect",
                "connect_error",
                "disconnect",
                "disconnecting",
                "newListener",
                "removeListener",
            ]
            .contains(&event.as_str())
            {
                return Err(invalid("Socket.IO lifecycle event names are reserved"));
            }
        }
        let mut names = vec![self.echo_event.clone(), self.ack_event.clone(),
            format!("{}.binary", self.echo_event), format!("{}.attachments", self.echo_event),
            format!("{}.attachments", self.ack_event)];
        if self.echo_event != "message" { names.push("message".into()); }
        let count = names.len();
        names.sort();
        names.dedup();
        if names.len() != count {
            return Err(invalid("Echo, binary, attachment and acknowledgement events must be distinct"));
        }
        Ok(())
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MqttServerConfig {
    pub tls: Option<Box<crate::HttpServerTlsFiles>>,
    pub transport: MqttServerTransport,
    pub username: String,
    pub password: String,
    pub max_connections: usize,
    pub max_payload_bytes: usize,
    pub max_inflight: usize,
}
impl Default for MqttServerConfig {
    fn default() -> Self {
        Self {
            tls: None,
            transport: MqttServerTransport::Tcp,
            username: String::new(),
            password: String::new(),
            max_connections: 128,
            max_payload_bytes: 1024 * 1024,
            max_inflight: 100,
        }
    }
}
impl MqttServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        if let Some(tls) = &self.tls {
            tls.validate()?;
        }
        if !self.username.is_empty() || !self.password.is_empty() {
            text(&self.username, "Test username", 128)?;
            text(&self.password, "Test password", 128)?;
        }
        if !(1..=1024).contains(&self.max_connections)
            || !(1..=4 * 1024 * 1024).contains(&self.max_payload_bytes)
            || !(1..=1024).contains(&self.max_inflight)
        {
            return Err(invalid(
                "MQTT limits: connections 1-1024, payload 1-4194304 bytes, inflight 1-1024",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MqttServerTransport {
    #[default]
    Tcp,
    Websocket,
}
impl std::fmt::Debug for MqttServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttServerConfig")
            .field("transport", &self.transport)
            .finish_non_exhaustive()
    }
}
impl std::fmt::Debug for SocketIoServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocketIoServerConfig")
            .finish_non_exhaustive()
    }
}
