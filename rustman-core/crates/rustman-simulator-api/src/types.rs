use std::collections::BTreeSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use crate::{
    GraphqlServerConfig, MqttServerConfig, SocketIoServerConfig, SseServerConfig,
    WebSocketServerConfig,
};
use serde::{Deserialize, Serialize};

const MAX_PROFILE_NAME_BYTES: usize = 128;
const MAX_SCENARIO_NAME_BYTES: usize = 64;
const MAX_HTTP_ROUTES: usize = 128;
const MAX_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_HTTP_DELAY_MS: u64 = 30_000;

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct SimulatorId(String);

impl SimulatorId {
    pub fn new(value: impl Into<String>) -> Result<Self, SimulatorError> {
        let value = value.into();
        if value.trim().is_empty() || value.len() > 128 {
            return Err(SimulatorError::InvalidConfiguration(
                "Simulator id must contain between 1 and 128 bytes".into(),
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SimulatorId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SimulatorKind {
    Coap,
    Grpc,
    Http,
    WebSocket,
    Graphql,
    Sse,
    SocketIo,
    Mqtt,
    Tcp,
    Udp,
    OAuth,
}

impl SimulatorKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Coap => "CoAP",
            Self::Grpc => "gRPC",
            Self::Http => "HTTP",
            Self::WebSocket => "WebSocket",
            Self::Graphql => "GraphQL",
            Self::Sse => "SSE",
            Self::SocketIo => "Socket.IO",
            Self::Mqtt => "MQTT",
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
            Self::OAuth => "OAuth",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimulatorProfile {
    pub name: String,
    pub kind: SimulatorKind,
    pub bind: SocketAddr,
    #[serde(default = "default_scenario")]
    pub scenario: String,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub allow_non_loopback: bool,
    #[serde(default)]
    pub config: SimulatorConfig,
}

impl SimulatorProfile {
    pub fn loopback(kind: SimulatorKind) -> Self {
        Self {
            name: format!("Local {} service", kind.label()),
            kind,
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            scenario: default_scenario(),
            seed: 0,
            allow_non_loopback: false,
            config: SimulatorConfig::for_kind(kind),
        }
    }

    pub fn validate(&self) -> Result<(), SimulatorError> {
        if self.kind == SimulatorKind::OAuth && !self.bind.ip().is_loopback() {
            return Err(SimulatorError::InvalidConfiguration("OAuth development fixtures only support loopback addresses".into()));
        }
        let name = self.name.trim();
        if name.is_empty() || name.len() > MAX_PROFILE_NAME_BYTES {
            return Err(SimulatorError::InvalidConfiguration(format!(
                "Simulator name must contain between 1 and {MAX_PROFILE_NAME_BYTES} bytes"
            )));
        }
        if !valid_slug(&self.scenario, MAX_SCENARIO_NAME_BYTES) {
            return Err(SimulatorError::InvalidConfiguration(
                "Scenario must be a non-empty ASCII slug of at most 64 bytes".into(),
            ));
        }
        if !self.bind.ip().is_loopback() && !self.allow_non_loopback {
            return Err(SimulatorError::ExternalBindRequiresApproval(
                self.bind.to_string(),
            ));
        }
        match (&self.kind, &self.config) {
            (SimulatorKind::Coap, SimulatorConfig::Coap(config)) => config.validate()?,
            (SimulatorKind::Grpc, SimulatorConfig::Grpc(config)) => config.validate()?,
            (SimulatorKind::Http, SimulatorConfig::Http(config)) => {
                config.validate()?;
                if config.tls.is_some() && !self.bind.ip().is_loopback() {
                    return Err(SimulatorError::InvalidConfiguration(
                        "HTTPS fixtures currently require a loopback bind address".into(),
                    ));
                }
            }
            (SimulatorKind::Http, SimulatorConfig::Basic) => {}
            (_, SimulatorConfig::Basic) => {}
            (SimulatorKind::WebSocket, SimulatorConfig::WebSocket(config)) => config.validate()?,
            (SimulatorKind::Sse, SimulatorConfig::Sse(config)) => config.validate()?,
            (SimulatorKind::Graphql, SimulatorConfig::Graphql(config)) => config.validate()?,
            (SimulatorKind::SocketIo, SimulatorConfig::SocketIo(config)) => config.validate()?,
            (SimulatorKind::Mqtt, SimulatorConfig::Mqtt(config)) => config.validate()?,
            (SimulatorKind::OAuth, SimulatorConfig::OAuth(config)) => config.validate()?,
            (SimulatorKind::Tcp, SimulatorConfig::Tcp(config))
            | (SimulatorKind::Udp, SimulatorConfig::Udp(config)) => config.validate_for(self.kind)?,
            _ => {
                return Err(SimulatorError::InvalidConfiguration(
                    "Configuration does not match the service protocol".into(),
                ))
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum SimulatorConfig {
    Coap(crate::CoapServerConfig),
    Grpc(Box<crate::GrpcServerConfig>),
    #[default]
    Basic,
    Http(HttpServerConfig),
    WebSocket(WebSocketServerConfig),
    Sse(SseServerConfig),
    Graphql(GraphqlServerConfig),
    SocketIo(SocketIoServerConfig),
    Mqtt(MqttServerConfig),
    Tcp(crate::SocketServerConfig),
    Udp(crate::SocketServerConfig),
    OAuth(Box<crate::OAuthServerConfig>),
}

impl SimulatorConfig {
    pub fn for_kind(kind: SimulatorKind) -> Self {
        match kind {
            SimulatorKind::Coap => Self::Coap(Default::default()),
            SimulatorKind::Grpc => Self::Grpc(Default::default()),
            SimulatorKind::Http => Self::Http(HttpServerConfig::default()),
            SimulatorKind::WebSocket => Self::WebSocket(WebSocketServerConfig::default()),
            SimulatorKind::Sse => Self::Sse(SseServerConfig::default()),
            SimulatorKind::Graphql => Self::Graphql(GraphqlServerConfig::default()),
            SimulatorKind::SocketIo => Self::SocketIo(SocketIoServerConfig::default()),
            SimulatorKind::Mqtt => Self::Mqtt(MqttServerConfig::default()),
            SimulatorKind::Tcp => Self::Tcp(crate::SocketServerConfig::default()),
            SimulatorKind::Udp => Self::Udp(crate::SocketServerConfig::default()),
            SimulatorKind::OAuth => Self::OAuth(Box::default()),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpServerConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<crate::HttpServerTlsFiles>,
    #[serde(default)]
    pub routes: Vec<HttpRouteConfig>,
}

impl HttpServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        if let Some(tls) = &self.tls {
            tls.validate()?;
        }
        if self.routes.len() > MAX_HTTP_ROUTES {
            return Err(SimulatorError::InvalidConfiguration(format!(
                "HTTP services support at most {MAX_HTTP_ROUTES} custom routes"
            )));
        }

        let mut routes = BTreeSet::new();
        let mut fallbacks = BTreeSet::new();
        for route in &self.routes {
            route.validate()?;
            if !route.enabled {
                continue;
            }
            let path = (route.method, route.path.clone());
            if fallbacks.contains(&path) {
                return Err(SimulatorError::InvalidConfiguration("An unconditional HTTP fallback must follow all candidates for its method/path".into()));
            }
            if route.response.conditions.unconditional() { fallbacks.insert(path); }
            let key = (route.method, route.path.clone(), route.response.conditions.canonical());
            if !routes.insert(key) {
                return Err(SimulatorError::InvalidConfiguration(format!(
                    "Duplicate HTTP route: {} {}",
                    route.method.label(),
                    route.path
                )));
            }
            if route.method == HttpRouteMethod::Any
                && self.routes.iter().any(|candidate| {
                    candidate.enabled
                        && candidate.path == route.path
                        && candidate.method != HttpRouteMethod::Any
                })
            {
                return Err(SimulatorError::InvalidConfiguration(format!(
                    "The ANY route for {} conflicts with a method-specific route",
                    route.path
                )));
            }
        }
        crate::http_routes::validate_paths(&self.routes)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpRouteConfig {
    pub name: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    pub method: HttpRouteMethod,
    pub path: String,
    pub response: HttpResponseConfig,
}

impl HttpRouteConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        if self.name.trim().is_empty() || self.name.len() > MAX_PROFILE_NAME_BYTES {
            return Err(SimulatorError::InvalidConfiguration(
                "HTTP route name must contain between 1 and 128 bytes".into(),
            ));
        }
        if !self.path.starts_with('/')
            || self.path.len() > 1024
            || self.path.contains('?')
            || self.path.contains('#')
        {
            return Err(SimulatorError::InvalidConfiguration(format!(
                "HTTP route '{}' must be an absolute path without a query or fragment",
                self.path
            )));
        }
        self.response.validate()?;
        crate::http_routes::validate_route(self)
    }
}

fn enabled() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpRouteMethod {
    #[default]
    Any,
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl HttpRouteMethod {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Any => "ANY",
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpResponseConfig {
    #[serde(default)]
    pub sequence: Vec<crate::HttpSequenceStep>,
    #[serde(default)]
    pub exhaustion: crate::HttpSequenceExhaustion,
    /// Eligibility of this response candidate; method/path remain on its route.
    #[serde(default)]
    pub conditions: crate::HttpConditions,
    #[serde(default = "default_http_status")]
    pub status: u16,
    #[serde(default)]
    pub headers: Vec<HttpHeaderConfig>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub delay_ms: u64,
}

impl Default for HttpResponseConfig {
    fn default() -> Self {
        Self {
            sequence: Vec::new(),
            exhaustion: Default::default(),
            conditions: Default::default(),
            status: default_http_status(),
            headers: vec![HttpHeaderConfig {
                name: "content-type".into(),
                value: "application/json".into(),
                enabled: true,
            }],
            body: "{\"message\":\"Hello from Rustman\"}".into(),
            delay_ms: 0,
        }
    }
}

impl HttpResponseConfig {
    fn validate(&self) -> Result<(), SimulatorError> {
        crate::validate_http_sequence(&self.sequence)?;
        self.conditions.validate()?;
        if !(100..=599).contains(&self.status) {
            return Err(SimulatorError::InvalidConfiguration(
                "HTTP response status must be between 100 and 599".into(),
            ));
        }
        if self.delay_ms > MAX_HTTP_DELAY_MS {
            return Err(SimulatorError::InvalidConfiguration(format!(
                "HTTP response delay cannot exceed {MAX_HTTP_DELAY_MS} ms"
            )));
        }
        if self.body.len() > MAX_HTTP_BODY_BYTES {
            return Err(SimulatorError::InvalidConfiguration(format!(
                "HTTP response body cannot exceed {MAX_HTTP_BODY_BYTES} bytes"
            )));
        }
        if self.headers.len() > 64 {
            return Err(SimulatorError::InvalidConfiguration(
                "HTTP responses support at most 64 headers".into(),
            ));
        }
        for header in &self.headers {
            if header.enabled
                && (header.name.trim().is_empty()
                    || header.name.len() > 256
                    || header.value.len() > 8192)
            {
                return Err(SimulatorError::InvalidConfiguration(
                    "HTTP response header name or value is invalid".into(),
                ));
            }
        }
        Ok(())
    }
}

fn default_http_status() -> u16 {
    200
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpHeaderConfig {
    pub name: String,
    pub value: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn default_scenario() -> String {
    "basic".into()
}

fn valid_slug(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimulatorEndpoint {
    pub name: String,
    pub uri: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimulatorState {
    Starting,
    Ready,
    Stopping,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimulatorInstance {
    pub id: SimulatorId,
    pub profile: SimulatorProfile,
    pub state: SimulatorState,
    pub bound_address: SocketAddr,
    pub endpoints: Vec<SimulatorEndpoint>,
    pub scenario_version: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum SimulatorCommand {
    RuntimeSnapshot { simulator_id: SimulatorId },
    ClearObservations { simulator_id: SimulatorId },
    ValidateGrpcCustom { config: Box<crate::GrpcCustomConfig> },
    SendLiveEvent { simulator_id: SimulatorId, event: crate::LiveServiceEvent },
    SendLiveEventTo { simulator_id: SimulatorId, event: crate::LiveServiceEvent, target: crate::LiveEventTarget },
    ListLivePeers { simulator_id: SimulatorId },
    InspectHttp { simulator_id: SimulatorId, action: crate::HttpInspectionAction },
    Start { profile: SimulatorProfile },
    Stop { simulator_id: SimulatorId },
    Reset { simulator_id: SimulatorId },
    List,
    Shutdown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", content = "data", rename_all = "snake_case")]
pub enum SimulatorResult {
    RuntimeSnapshot(crate::ServiceRuntimeSnapshot),
    ObservationsCleared,
    GrpcCustomValidated,
    LiveEventQueued { receivers: usize },
    LivePeers(crate::LivePeerSnapshot),
    HttpInspection(crate::HttpInspectionSnapshot),
    Started(SimulatorInstance),
    Stopped,
    Reset(SimulatorInstance),
    Instances(Vec<SimulatorInstance>),
    Shutdown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficDirection {
    ClientToServer,
    ServerToClient,
    System,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SimulatorEvent {
    PeersChanged {
        simulator_id: SimulatorId,
        peers: Vec<SocketAddr>,
    },
    StateChanged {
        instance: Box<SimulatorInstance>,
    },
    Traffic {
        simulator_id: SimulatorId,
        sequence: u64,
        direction: TrafficDirection,
        summary: String,
    },
    Reset {
        simulator_id: SimulatorId,
    },
    Lagged {
        skipped: u64,
    },
    Failed {
        simulator_id: Option<SimulatorId>,
        message: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SimulatorError {
    #[error("Invalid simulator configuration: {0}")]
    InvalidConfiguration(String),
    #[error("Binding a simulator to {0} requires explicit network exposure approval")]
    ExternalBindRequiresApproval(String),
    #[error("{0} local service is not available")]
    UnsupportedProtocol(&'static str),
    #[error("{0} simulator worker executable is unavailable")]
    WorkerUnavailable(&'static str),
    #[error("Simulator not found: {0}")]
    NotFound(String),
    #[error("Simulator capacity has been reached")]
    CapacityReached,
    #[error("Unable to bind local simulator: {0}")]
    Bind(String),
    #[error("Simulator runtime failed: {0}")]
    Runtime(String),
}

impl SimulatorError {
    pub fn user_message(&self) -> String {
        match self {
            Self::InvalidConfiguration(message) | Self::Bind(message) | Self::Runtime(message) => {
                message.clone()
            }
            _ => self.to_string(),
        }
    }
}
