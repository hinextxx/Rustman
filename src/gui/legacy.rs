//! Read-only DTOs for pre-native desktop documents.

use rustman_application::domain::request::{
    Authorization, HttpBody, HttpDefinition, HttpMethod, InputRow, MultipartPart, PartValue,
    ProtocolDefinition, RequestDefinition, RequestPolicy, Scripts, WebSocketDefinition,
    WebSocketPayload,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LegacyMappingError {
    #[error("unsupported or invalid legacy request field: {0}")]
    UnsupportedField(&'static str),
    #[error("invalid legacy request policy type: {0}")]
    InvalidPolicy(&'static str),
    #[error("multipart field type depends on template expansion")]
    TemplateDependentMultipart,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyRequest {
    pub name: String,
    pub url: String,
    pub params: Vec<LegacyRow>,
    pub headers: Vec<LegacyRow>,
    pub auth: LegacyAuth,
    pub scripts: LegacyScripts,
    pub settings: LegacySettings,
    pub protocol: LegacyProtocol,
}

impl LegacyRequest {
    pub(crate) fn into_native(self) -> Result<RequestDefinition, LegacyMappingError> {
        let parameters = self.params.into_iter().map(InputRow::from).collect();
        let headers = self.headers.into_iter().map(InputRow::from).collect();
        let auth = self.auth.into_native();
        let scripts = self.scripts.into_native();
        let policy = self.settings.into_native()?;
        let protocol = match self.protocol {
            LegacyProtocol::Http { method, body } => ProtocolDefinition::Http(HttpDefinition {
            tls_profile: None,
                method: method.into_native(),
                url: self.url,
                parameters,
                headers,
                body: body.into_native()?,
                auth,
                scripts,
                policy,
            }),
            LegacyProtocol::Websocket { messages } => {
                if !messages.is_empty() {
                    return Err(LegacyMappingError::UnsupportedField(
                        "archived websocket messages",
                    ));
                }
                ProtocolDefinition::Websocket(WebSocketDefinition {
                security: Default::default(),
                    url: self.url,
                    parameters,
                    headers,
                    auth,
                    scripts,
                    policy,
                    subprotocols: Vec::new(),
                payload_encoding: rustman_application::domain::request::PayloadEncoding::Text,
                    payload: WebSocketPayload::Text {
                        content: String::new(),
                    },
                })
            }
        };
        Ok(RequestDefinition {
            name: self.name,
            protocol,
            variables: Vec::new(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyRow {
    pub enabled: bool,
    pub data: (String, String),
}

impl From<LegacyRow> for InputRow {
    fn from(row: LegacyRow) -> Self {
        Self {
            enabled: row.enabled,
            key: row.data.0,
            value: row.data.1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LegacyAuth {
    NoAuth,
    BasicAuth { username: String, password: String },
    BearerToken { token: String },
}

impl LegacyAuth {
    fn into_native(self) -> Authorization {
        match self {
            Self::NoAuth => Authorization::None,
            Self::BasicAuth { username, password } => Authorization::Basic { username, password },
            Self::BearerToken { token } => Authorization::Bearer { token },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyScripts {
    pub pre_request_script: Option<String>,
    pub post_request_script: Option<String>,
}

impl LegacyScripts {
    fn into_native(self) -> Scripts {
        Scripts {
            before: self.pre_request_script,
            after: self.post_request_script,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacySettings {
    pub use_config_proxy: LegacySetting,
    pub allow_redirects: LegacySetting,
    pub timeout: LegacySetting,
    pub store_received_cookies: LegacySetting,
    pub pretty_print_response_content: LegacySetting,
    pub accept_invalid_certs: LegacySetting,
    pub accept_invalid_hostnames: LegacySetting,
}

impl LegacySettings {
    fn into_native(self) -> Result<RequestPolicy, LegacyMappingError> {
        Ok(RequestPolicy {
            use_workspace_proxy: self.use_config_proxy.flag("use_config_proxy")?,
            follow_redirects: self.allow_redirects.flag("allow_redirects")?,
            timeout_ms: self.timeout.number("timeout")?,
            store_received_cookies: self
                .store_received_cookies
                .flag("store_received_cookies")?,
            pretty_print_response: self
                .pretty_print_response_content
                .flag("pretty_print_response_content")?,
            accept_invalid_certificates: self
                .accept_invalid_certs
                .flag("accept_invalid_certs")?,
            accept_invalid_hostnames: self
                .accept_invalid_hostnames
                .flag("accept_invalid_hostnames")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum LegacySetting {
    Bool(bool),
    U32(u32),
}

impl LegacySetting {
    fn flag(self, name: &'static str) -> Result<bool, LegacyMappingError> {
        match self {
            Self::Bool(value) => Ok(value),
            Self::U32(_) => Err(LegacyMappingError::InvalidPolicy(name)),
        }
    }

    fn number(self, name: &'static str) -> Result<u32, LegacyMappingError> {
        match self {
            Self::U32(value) => Ok(value),
            Self::Bool(_) => Err(LegacyMappingError::InvalidPolicy(name)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub(crate) enum LegacyProtocol {
    #[serde(rename = "http", alias = "HTTP")]
    Http {
        method: LegacyHttpMethod,
        body: LegacyBody,
    },
    #[serde(rename = "websocket", alias = "WEBSOCKET")]
    Websocket {
        #[serde(default)]
        messages: Vec<serde_json::Value>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum LegacyHttpMethod {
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

impl LegacyHttpMethod {
    fn into_native(self) -> HttpMethod {
        match self {
            Self::Get => HttpMethod::Get,
            Self::Post => HttpMethod::Post,
            Self::Put => HttpMethod::Put,
            Self::Patch => HttpMethod::Patch,
            Self::Delete => HttpMethod::Delete,
            Self::Options => HttpMethod::Options,
            Self::Head => HttpMethod::Head,
            Self::Trace => HttpMethod::Trace,
            Self::Connect => HttpMethod::Connect,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LegacyBody {
    NoBody,
    File(String),
    Multipart(Vec<LegacyRow>),
    Form(Vec<LegacyRow>),
    Raw(String),
    Json(String),
    Xml(String),
    Html(String),
    Javascript(String),
}

impl LegacyBody {
    fn into_native(self) -> Result<HttpBody, LegacyMappingError> {
        Ok(match self {
            Self::NoBody => HttpBody::None,
            Self::File(path) => HttpBody::File { path },
            Self::Form(rows) => HttpBody::Form {
                rows: rows.into_iter().map(InputRow::from).collect(),
            },
            Self::Multipart(rows) => HttpBody::Multipart {
                parts: rows
                    .into_iter()
                    .map(|row| multipart_part(row.enabled, row.data.0, row.data.1))
                    .collect::<Result<_, _>>()?,
            },
            Self::Raw(content) => text_body(content, "text/plain"),
            Self::Json(content) => text_body(content, "application/json"),
            Self::Xml(content) => text_body(content, "application/xml"),
            Self::Html(content) => text_body(content, "application/html"),
            Self::Javascript(content) => text_body(content, "application/javascript"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyGuiRow {
    pub key: String,
    pub value: String,
    pub enabled: bool,
}

impl From<LegacyGuiRow> for InputRow {
    fn from(row: LegacyGuiRow) -> Self {
        Self {
            enabled: row.enabled,
            key: row.key,
            value: row.value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum LegacyGuiBody {
    None,
    Multipart(Vec<LegacyGuiRow>),
    Form(Vec<LegacyGuiRow>),
    File(String),
    Raw(String),
    Json(String),
    Xml(String),
    Html(String),
    Javascript(String),
}

impl LegacyGuiBody {
    fn into_native(self) -> Result<HttpBody, LegacyMappingError> {
        Ok(match self {
            Self::None => HttpBody::None,
            Self::File(path) => HttpBody::File { path },
            Self::Form(rows) => HttpBody::Form {
                rows: rows.into_iter().map(InputRow::from).collect(),
            },
            Self::Multipart(rows) => HttpBody::Multipart {
                parts: rows
                    .into_iter()
                    .map(|row| multipart_part(row.enabled, row.key, row.value))
                    .collect::<Result<_, _>>()?,
            },
            Self::Raw(content) => HttpBody::Text {
                content,
                media_type: None,
            },
            Self::Json(content) => text_body(content, "application/json"),
            Self::Xml(content) => text_body(content, "application/xml"),
            Self::Html(content) => text_body(content, "application/html"),
            Self::Javascript(content) => text_body(content, "application/javascript"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyGuiSettings {
    pub use_config_proxy: bool,
    pub allow_redirects: bool,
    pub timeout_ms: u32,
    pub store_received_cookies: bool,
    pub pretty_print_response_content: bool,
    pub accept_invalid_certs: bool,
    pub accept_invalid_hostnames: bool,
}

impl Default for LegacyGuiSettings {
    fn default() -> Self {
        let policy = RequestPolicy::default();
        Self {
            use_config_proxy: policy.use_workspace_proxy,
            allow_redirects: policy.follow_redirects,
            timeout_ms: policy.timeout_ms,
            store_received_cookies: policy.store_received_cookies,
            pretty_print_response_content: policy.pretty_print_response,
            accept_invalid_certs: policy.accept_invalid_certificates,
            accept_invalid_hostnames: policy.accept_invalid_hostnames,
        }
    }
}

impl LegacyGuiSettings {
    fn into_native(self) -> RequestPolicy {
        RequestPolicy {
            use_workspace_proxy: self.use_config_proxy,
            follow_redirects: self.allow_redirects,
            timeout_ms: self.timeout_ms,
            store_received_cookies: self.store_received_cookies,
            pretty_print_response: self.pretty_print_response_content,
            accept_invalid_certificates: self.accept_invalid_certs,
            accept_invalid_hostnames: self.accept_invalid_hostnames,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(Default)]
pub(crate) enum LegacyDraftAuth {
    #[default]
    None,
    Basic { username: String },
    Bearer,
}

impl LegacyDraftAuth {
    fn into_native(self) -> Authorization {
        match self {
            Self::None => Authorization::None,
            Self::Basic { username } => Authorization::Basic {
                username,
                password: String::new(),
            },
            Self::Bearer => Authorization::Bearer {
                token: String::new(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum LegacyDraftProtocol {
    Http {
        method: String,
        body: LegacyGuiBody,
    },
    Websocket {
        message_type: String,
        message_content: String,
        message_bytes: Vec<u8>,
    },
}

impl Default for LegacyDraftProtocol {
    fn default() -> Self {
        Self::Http {
            method: "GET".to_string(),
            body: LegacyGuiBody::None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LegacyRestDraft {
    pub id: String,
    pub name: String,
    pub url: String,
    pub params: Vec<LegacyGuiRow>,
    pub headers: Vec<LegacyGuiRow>,
    pub auth: LegacyDraftAuth,
    pub pre_request_script: Option<String>,
    pub post_request_script: Option<String>,
    pub settings: LegacyGuiSettings,
    pub protocol: LegacyDraftProtocol,
}

impl LegacyRestDraft {
    pub(crate) fn clone_into_native(&self) -> Result<RequestDefinition, LegacyMappingError> {
        self.clone().into_native()
    }

    pub(crate) fn into_native(self) -> Result<RequestDefinition, LegacyMappingError> {
        let parameters = self.params.into_iter().map(InputRow::from).collect();
        let headers = self.headers.into_iter().map(InputRow::from).collect();
        let auth = self.auth.into_native();
        let scripts = Scripts {
            before: self.pre_request_script,
            after: self.post_request_script,
        };
        let policy = self.settings.into_native();
        let protocol = match self.protocol {
            LegacyDraftProtocol::Http { method, body } => {
                ProtocolDefinition::Http(HttpDefinition {
            tls_profile: None,
                    method: parse_method(&method)?,
                    url: self.url,
                    parameters,
                    headers,
                    body: body.into_native()?,
                    auth,
                    scripts,
                    policy,
                })
            }
            LegacyDraftProtocol::Websocket {
                message_type,
                message_content,
                message_bytes,
            } => ProtocolDefinition::Websocket(WebSocketDefinition {
                security: Default::default(),
                url: self.url,
                parameters,
                headers,
                auth,
                scripts,
                policy,
                subprotocols: Vec::new(),
                payload_encoding: rustman_application::domain::request::PayloadEncoding::Text,
                payload: websocket_payload(&message_type, message_content, message_bytes)?,
            }),
        };
        Ok(RequestDefinition {
            name: self.name,
            protocol,
            variables: Vec::new(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LegacyRestDraftWorkspace {
    pub version: u32,
    pub active_request_id: Option<String>,
    pub open_request_ids: Vec<String>,
    pub drafts: Vec<LegacyRestDraft>,
}

impl Default for LegacyRestDraftWorkspace {
    fn default() -> Self {
        Self {
            version: 1,
            active_request_id: None,
            open_request_ids: Vec::new(),
            drafts: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyHistoryEntry {
    pub id: String,
    pub created_at_ms: i64,
    pub starred: bool,
    pub request: LegacyHistoryRequest,
    pub response: LegacyHistoryResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyHistoryRequest {
    pub name: String,
    pub url: String,
    pub method: String,
    pub params: Vec<LegacyGuiRow>,
    pub headers: Vec<LegacyGuiRow>,
    pub body: LegacyGuiBody,
    pub auth: LegacyAuth,
    pub pre_request_script: Option<String>,
    pub post_request_script: Option<String>,
    #[serde(default)]
    pub settings: LegacyGuiSettings,
}

impl LegacyHistoryRequest {
    pub(crate) fn clone_into_native(&self) -> Result<RequestDefinition, LegacyMappingError> {
        let request = self.clone();
        let protocol = ProtocolDefinition::Http(HttpDefinition {
            tls_profile: None,
            method: parse_method(&request.method)?,
            url: request.url,
            parameters: request.params.into_iter().map(InputRow::from).collect(),
            headers: request.headers.into_iter().map(InputRow::from).collect(),
            body: request.body.into_native()?,
            auth: request.auth.into_native(),
            scripts: Scripts {
                before: request.pre_request_script,
                after: request.post_request_script,
            },
            policy: request.settings.into_native(),
        });
        Ok(RequestDefinition {
            name: request.name,
            protocol,
            variables: Vec::new(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyHistoryResponse {
    pub status_code: Option<String>,
    pub duration: Option<String>,
}

fn parse_method(value: &str) -> Result<HttpMethod, LegacyMappingError> {
    match value {
        "GET" => Ok(HttpMethod::Get),
        "POST" => Ok(HttpMethod::Post),
        "PUT" => Ok(HttpMethod::Put),
        "PATCH" => Ok(HttpMethod::Patch),
        "DELETE" => Ok(HttpMethod::Delete),
        "OPTIONS" => Ok(HttpMethod::Options),
        "HEAD" => Ok(HttpMethod::Head),
        "TRACE" => Ok(HttpMethod::Trace),
        "CONNECT" => Ok(HttpMethod::Connect),
        _ => Err(LegacyMappingError::UnsupportedField("method")),
    }
}

fn text_body(content: String, media_type: &str) -> HttpBody {
    HttpBody::Text {
        content,
        media_type: Some(media_type.to_string()),
    }
}

fn multipart_part(
    enabled: bool,
    name: String,
    value: String,
) -> Result<MultipartPart, LegacyMappingError> {
    let value = if let Some(path) = value.strip_prefix("!!") {
        PartValue::File {
            path: path.to_string(),
            media_type: None,
        }
    } else {
        if value.starts_with("!!") || value.contains("{{") || value.contains("<<") {
            return Err(LegacyMappingError::TemplateDependentMultipart);
        }
        PartValue::Text { content: value }
    };
    Ok(MultipartPart {
        enabled,
        name,
        value,
    })
}

fn websocket_payload(
    kind: &str,
    content: String,
    bytes: Vec<u8>,
) -> Result<WebSocketPayload, LegacyMappingError> {
    match kind {
        "Binary" if content.is_empty() => Ok(WebSocketPayload::Binary { bytes }),
        "Ping" if content.is_empty() => Ok(WebSocketPayload::Ping { bytes }),
        "Pong" if content.is_empty() => Ok(WebSocketPayload::Pong { bytes }),
        "Text" if bytes.is_empty() => Ok(WebSocketPayload::Text { content }),
        "Close" if bytes.is_empty() => Ok(WebSocketPayload::Close {
            code: 1000,
            reason: content,
        }),
        _ => Err(LegacyMappingError::UnsupportedField(
            "websocket message editor",
        )),
    }
}
