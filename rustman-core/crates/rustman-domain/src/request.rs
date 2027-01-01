//! Native saved input, never a live client or an execution result.
use serde::{Deserialize, Serialize};

pub mod industrial;
pub use industrial::{IndustrialDefinition,IndustrialInput,OpcUaDefinition,PlcReadDefinition,PlcProtocol};
mod websocket;
pub use websocket::{WebSocketDefinition, WebSocketPayload};
pub mod serial;
pub use serial::SerialDraft;
mod sockets;
pub use sockets::{SocketDraft, SocketEncoding};
mod grpc;
pub use grpc::GrpcDefinition;
mod coap;
pub use coap::{CoapDefinition, CoapMethod};
mod nats;
pub use nats::{NatsDefinition, NatsJetStreamDefinition, NatsSubscriptionDefinition};
mod nats_security;
pub use nats_security::{NatsAuthenticationKind, NatsCredentialRef, NatsSecuritySelection};
mod redis;
mod redis_security;
pub use redis_security::{RedisCredentialRef, RedisSecuritySelection};
pub use redis::{RedisDefinition, RedisOperation, RedisPubSubDefinition, RedisPublicationDefinition, RedisSubscriptionMode, MAX_REDIS_PUBLICATION_INPUT};
pub use redis::{RedisWriteCondition, RedisWriteDefinition, RedisWriteExpiry};
mod network;
pub use network::*;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestDefinition {
    pub name: String,
    pub protocol: ProtocolDefinition,
    pub variables: Vec<InputRow>,
}

impl std::fmt::Debug for RequestDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestDefinition").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "input",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ProtocolDefinition {
    Industrial(IndustrialInput),
    Serial(SerialDraft),
    Coap(CoapDefinition),
    Nats(NatsDefinition),
    Redis(RedisDefinition),
    Grpc(GrpcDefinition),
    Http(HttpDefinition),
    Websocket(WebSocketDefinition),
    Graphql(GraphqlDefinition),
    Sse(SseDefinition),
    SocketIo(SocketIoDefinition),
    Mqtt(MqttDefinition),
    Tcp(SocketDraft),
    Udp(SocketDraft),
}

impl ProtocolDefinition {
    pub fn http_security(&self) -> Option<&crate::authentication::HttpSecurity> {
        match self {
            Self::Grpc(input) => Some(&input.security),
            Self::Websocket(input) => Some(&input.security),
            Self::SocketIo(input) => Some(&input.security),
            Self::Graphql(input) => Some(&input.security),
            Self::Sse(input) => Some(&input.options.security),
            _ => None,
        }
    }
    pub fn http_security_mut(&mut self) -> Option<&mut crate::authentication::HttpSecurity> {
        match self {
            Self::Grpc(input) => Some(&mut input.security),
            Self::Websocket(input) => Some(&mut input.security),
            Self::SocketIo(input) => Some(&mut input.security),
            Self::Graphql(input) => Some(&mut input.security),
            Self::Sse(input) => Some(&mut input.options.security),
            _ => None,
        }
    }
    pub fn session_authorization(&self) -> Option<crate::authentication::SessionAuthorization> {
        use crate::authentication::SessionAuthorization;
        match self {
            Self::Http(http) => match &http.auth {
                Authorization::ApiKey(config) => Some(SessionAuthorization::ApiKey(config.clone())),
                Authorization::OAuth(config) => Some(SessionAuthorization::OAuth(config.clone())),
                _ => None,
            },
            _ => self.http_security().and_then(|s| s.authentication.clone()),
        }
    }
    pub fn set_session_authorization(
        &mut self,
        value: Option<crate::authentication::SessionAuthorization>,
    ) -> Result<(), &'static str> {
        use crate::authentication::SessionAuthorization;
        if let Self::Http(http) = self {
            http.auth = match value {
                Some(SessionAuthorization::ApiKey(config)) => Authorization::ApiKey(config),
                Some(SessionAuthorization::OAuth(config)) => Authorization::OAuth(config),
                None => Authorization::None,
            };
        } else {
            self.http_security_mut().ok_or("Session authentication is supported by REST, WebSocket, Socket.IO, GraphQL and SSE only")?.authentication = value;
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpDefinition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_profile: Option<crate::tls::TlsProfileRef>,
    pub method: HttpMethod,
    pub url: String,
    pub parameters: Vec<InputRow>,
    pub headers: Vec<InputRow>,
    pub body: HttpBody,
    pub auth: Authorization,
    pub scripts: Scripts,
    pub policy: RequestPolicy,
}

impl Default for HttpDefinition {
    fn default() -> Self {
        Self {
            tls_profile: None,
            method: HttpMethod::Get,
            url: String::new(),
            parameters: Vec::new(),
            headers: Vec::new(),
            body: HttpBody::None,
            auth: Authorization::None,
            scripts: Scripts::default(),
            policy: RequestPolicy::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    Head,
    Trace,
    Connect,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputRow {
    pub enabled: bool,
    pub key: String,
    pub value: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum HttpBody {
    None,
    Text {
        content: String,
        media_type: Option<String>,
    },
    File {
        path: String,
    },
    Form {
        rows: Vec<InputRow>,
    },
    Multipart {
        parts: Vec<MultipartPart>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MultipartPart {
    pub enabled: bool,
    pub name: String,
    pub value: PartValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PartValue {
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
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Authorization {
    ApiKey(crate::authentication::ApiKeyAuth),
    #[serde(rename = "oauth2")]
    OAuth(crate::authentication::OAuthConfig),
    None,
    Basic {
        username: String,
        password: String,
    },
    Bearer {
        token: String,
    },
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scripts {
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestPolicy {
    pub use_workspace_proxy: bool,
    pub follow_redirects: bool,
    pub timeout_ms: u32,
    pub store_received_cookies: bool,
    pub pretty_print_response: bool,
    pub accept_invalid_certificates: bool,
    pub accept_invalid_hostnames: bool,
}

impl Default for RequestPolicy {
    fn default() -> Self {
        Self {
            use_workspace_proxy: false,
            follow_redirects: true,
            timeout_ms: 30_000,
            store_received_cookies: true,
            pretty_print_response: true,
            accept_invalid_certificates: false,
            accept_invalid_hostnames: false,
        }
    }
}

impl RequestDefinition {
    pub fn empty_websocket() -> Self {
        Self {
            name: "Untitled WebSocket Request".into(),
            protocol: ProtocolDefinition::Websocket(WebSocketDefinition::default()),
            variables: Vec::new(),
        }
    }

    pub fn empty_http() -> Self {
        Self {
            name: "Untitled Request".into(),
            protocol: ProtocolDefinition::Http(HttpDefinition::default()),
            variables: Vec::new(),
        }
    }

    /// Save accepts unresolved templates and incomplete endpoints; execution validates transport input.
    pub fn validate_for_save(&self) -> Result<(), &'static str> {
        if let ProtocolDefinition::Redis(input) = &self.protocol {
            redis_security::endpoint::validate(&input.endpoint)?;
        }
        self.validate_for_open()
    }

    /// Native read only. An old Redis endpoint can be unavailable until replaced.
    pub fn validate_for_open(&self) -> Result<(), &'static str> {
        if let ProtocolDefinition::Redis(input) = &self.protocol {
            input.validate_for_open()?;
        }
        if let ProtocolDefinition::Nats(input) = &self.protocol {
            input.validate_for_save()?;
        }
        if self.name.trim().is_empty() || self.name.len() > 512 {
            return Err("Request name must contain 1 to 512 bytes");
        }
        if matches!(&self.protocol, ProtocolDefinition::SocketIo(s) if s.namespace_auth.len() > 16384)
        {
            return Err("Namespace authentication exceeds 16384 bytes");
        }
        if matches!(&self.protocol, ProtocolDefinition::Graphql(g) if g.connection_init.len() > 16384)
        {
            return Err("Connection init exceeds 16384 bytes");
        }
        if let ProtocolDefinition::SocketIo(s) = &self.protocol {
            if s.message_encoding == PayloadEncoding::Hex { return Err("Socket.IO message encoding must be JSON or Text"); }
            if s.attachments.len() > MAX_BINARY_ATTACHMENTS
                || s.attachments.iter().any(|a| a.name.is_empty() || a.name.len() > 255)
                || s.attachments.iter().try_fold(0usize, |sum, a| sum.checked_add(a.bytes.len()))
                    .is_none_or(|sum| sum > MAX_BINARY_ATTACHMENT_BYTES) {
                return Err("Socket.IO attachments require at most 8 named files totaling 256 KiB");
            }
        }
        Ok(())
    }

    pub fn new(name: impl Into<String>, protocol: ProtocolDefinition) -> Self {
        Self {
            name: name.into(),
            protocol,
            variables: Vec::new(),
        }
    }

    pub fn has_unavailable_credentials(&self) -> bool {
        match &self.protocol {
            ProtocolDefinition::Nats(nats) => nats.security.as_ref().is_some_and(|security| {
                security.tls_profile == crate::tls::TlsProfileRef::Unavailable
            }),
            ProtocolDefinition::Redis(redis) => redis.security.as_ref().is_some_and(|security| {
                security.tls_profile == crate::tls::TlsProfileRef::Unavailable
            }),
            ProtocolDefinition::Graphql(graphql) => graphql.auth.missing_required_credential(),
            ProtocolDefinition::Sse(sse) => sse.options.auth.missing_required_credential(),
            ProtocolDefinition::SocketIo(socketio) => {
                socketio.namespace_auth.trim().is_empty()
                    && socketio.auth_enabled
                    && socketio.auth_kind == SocketIoAuthKind::Bearer
                    && socketio.auth_token.value().is_none()
            }
            ProtocolDefinition::Mqtt(mqtt) => mqtt.password.value().is_none(),
            ProtocolDefinition::Http(_)
            | ProtocolDefinition::Websocket(_)
            | ProtocolDefinition::Tcp(_)
            | ProtocolDefinition::Udp(_)
            | ProtocolDefinition::Serial(_) | ProtocolDefinition::Grpc(_) | ProtocolDefinition::Coap(_) | ProtocolDefinition::Industrial(_) => false,
        }
    }
}
