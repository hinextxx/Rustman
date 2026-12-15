//! Raw saved editor input, deliberately separate from resolved transport configurations.
use super::InputRow;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PayloadEncoding {
    #[default]
    Json,
    Text,
    Hex,
}

impl PayloadEncoding {
    pub const fn label(self) -> &'static str {
        match self { Self::Json => "JSON", Self::Text => "Text", Self::Hex => "Hex" }
    }
    pub fn from_label(label: &str) -> Option<Self> {
        match label { "JSON" => Some(Self::Json), "Text" => Some(Self::Text), "Hex" => Some(Self::Hex), _ => None }
    }
    pub fn is_default(&self) -> bool { *self == Self::default() }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum SecretInput {
    Known(String),
    Unavailable,
}
impl Default for SecretInput {
    fn default() -> Self {
        Self::Known(String::new())
    }
}
impl SecretInput {
    pub fn value(&self) -> Option<&str> {
        match self {
            Self::Known(v) => Some(v),
            Self::Unavailable => None,
        }
    }
}
impl std::fmt::Debug for SecretInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Known(_) => "SecretInput::Known([redacted])",
            Self::Unavailable => "SecretInput::Unavailable",
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeaderAuthKind {
    #[default]
    None,
    Basic,
    Bearer,
    ApiKey,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeaderAuthorization {
    pub enabled: bool,
    pub kind: HeaderAuthKind,
    /// Retained even when another auth type is active.
    pub username: String,
    pub password: SecretInput,
    /// Shared value for bearer and x-api-key authentication.
    pub token: SecretInput,
}
impl HeaderAuthorization {
    pub fn missing_required_credential(&self) -> bool {
        self.enabled
            && match self.kind {
                HeaderAuthKind::None => false,
                HeaderAuthKind::Basic => self.password.value().is_none(),
                HeaderAuthKind::Bearer | HeaderAuthKind::ApiKey => self.token.value().is_none(),
            }
    }
}
impl Default for HeaderAuthorization {
    fn default() -> Self {
        Self {
            enabled: true,
            kind: HeaderAuthKind::None,
            username: String::new(),
            password: SecretInput::default(),
            token: SecretInput::default(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphqlDefinition {
    /// User-authored JSON/templates, separate from HTTP handshake headers.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub connection_init: String,
    #[serde(default, skip_serializing_if = "crate::authentication::HttpSecurity::is_default")]
    pub security: crate::authentication::HttpSecurity,
    #[serde(default = "default_graphql_timeout", skip_serializing_if = "is_default_graphql_timeout")]
    pub operation_timeout_ms: u64,
    pub url: String,
    pub query: String,
    /// Incomplete JSON and templates are valid saved input, not parsed execution variables.
    pub variables: String,
    pub operation_name: String,
    pub headers: Vec<InputRow>,
    pub auth: HeaderAuthorization,
}

pub fn default_graphql_timeout() -> u64 { 30_000 }
fn is_default_graphql_timeout(value: &u64) -> bool { *value == default_graphql_timeout() }

impl Default for GraphqlDefinition {
    fn default() -> Self {
        Self { connection_init: String::new(), security: Default::default(), operation_timeout_ms: default_graphql_timeout(), url: String::new(), query: String::new(), variables: String::new(), operation_name: String::new(), headers: Vec::new(), auth: HeaderAuthorization::default() }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SseDefinition {
    pub url: String,
    pub event_type: String,
    #[serde(default, skip_serializing_if = "SseOptions::is_default")]
    pub options: SseOptions,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SseOptions {
    #[serde(default, skip_serializing_if = "crate::authentication::HttpSecurity::is_default")]
    pub security: crate::authentication::HttpSecurity,
    pub headers: Vec<InputRow>,
    pub auth: HeaderAuthorization,
}

impl SseOptions {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

impl std::fmt::Debug for SseOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SseOptions").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocketIoAuthKind {
    #[default]
    None,
    Bearer,
}

pub const MAX_BINARY_ATTACHMENTS: usize = 8;
pub const MAX_BINARY_ATTACHMENT_BYTES: usize = 256 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BinaryAttachment {
    pub name: String,
    pub bytes: Vec<u8>,
}
impl std::fmt::Debug for BinaryAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BinaryAttachment").field("byte_len", &self.bytes.len()).finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketIoDefinition {
    #[serde(default)]
    pub request_ack: bool,
    #[serde(default, skip_serializing_if = "PayloadEncoding::is_default")]
    pub message_encoding: PayloadEncoding,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<BinaryAttachment>,
    #[serde(default, skip_serializing_if = "crate::authentication::HttpSecurity::is_default")]
    pub security: crate::authentication::HttpSecurity,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub namespace_auth: String,
    pub url: String,
    pub path: String,
    pub event: String,
    pub message: String,
    pub auth_enabled: bool,
    pub auth_kind: SocketIoAuthKind,
    pub auth_token: SecretInput,
}
impl Default for SocketIoDefinition {
    fn default() -> Self {
        Self {
            request_ack: false,
            message_encoding: Default::default(),
            attachments: Vec::new(),
            security: Default::default(),
            namespace_auth: String::new(),
            url: String::new(),
            path: "/socket.io".into(),
            event: String::new(),
            message: String::new(),
            auth_enabled: true,
            auth_kind: SocketIoAuthKind::None,
            auth_token: SecretInput::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MqttQos {
    #[default]
    AtMostOnce,
    AtLeastOnce,
    ExactlyOnce,
}
impl MqttQos {
    pub const ALL: [Self; 3] = [Self::AtMostOnce, Self::AtLeastOnce, Self::ExactlyOnce];
    pub const fn level(self) -> u8 {
        match self {
            Self::AtMostOnce => 0,
            Self::AtLeastOnce => 1,
            Self::ExactlyOnce => 2,
        }
    }
    pub const fn from_level(level: u8) -> Option<Self> {
        match level {
            0 => Some(Self::AtMostOnce),
            1 => Some(Self::AtLeastOnce),
            2 => Some(Self::ExactlyOnce),
            _ => None,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MqttMessageInput {
    pub topic: String,
    pub message: String,
    pub qos: MqttQos,
    pub retain: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MqttSubscriptionInput {
    pub topic: String,
    pub qos: MqttQos,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MqttDefinition {
    #[serde(default, skip_serializing_if = "PayloadEncoding::is_default")]
    pub publish_encoding: PayloadEncoding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_profile: Option<crate::tls::TlsProfileRef>,
    pub url: String,
    pub client_id: String,
    pub username: String,
    pub password: SecretInput,
    pub keep_alive: String,
    pub clean_session: bool,
    pub last_will: MqttMessageInput,
    pub publish: MqttMessageInput,
    pub subscriptions: Vec<MqttSubscriptionInput>,
}
impl Default for MqttDefinition {
    fn default() -> Self {
        Self {
            publish_encoding: PayloadEncoding::default(),
            tls_profile: None,
            url: String::new(),
            client_id: "rustman".into(),
            username: String::new(),
            password: SecretInput::default(),
            keep_alive: "60".into(),
            clean_session: true,
            last_will: MqttMessageInput::default(),
            publish: MqttMessageInput::default(),
            subscriptions: Vec::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputValue {
    pub enabled: bool,
    pub value: String,
}
impl From<&str> for InputValue {
    fn from(value: &str) -> Self {
        Self {
            enabled: true,
            value: value.into(),
        }
    }
}
