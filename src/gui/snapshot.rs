use serde::{Deserialize, Serialize};

#[path = "snapshot/websocket.rs"]
mod websocket;
pub use websocket::WsMessageItem;

use rustman_application::domain::request::{
    Authorization, HttpBody, InputRow, MultipartPart, PartValue, RequestDefinition, RequestPolicy,
};

pub const DRAFT_REQUEST_ID: &str = "__gui-draft-request__";

#[derive(Debug, Clone, Default)]
pub struct GuiSnapshot {
    pub environment_documents: std::collections::HashMap<String, rustman_application::catalog::Versioned<rustman_application::domain::catalog::Environment>>,
    pub request_authoring: std::collections::HashMap<String, rustman_application::requests::RequestAuthoring>,
    pub oauth_statuses: std::collections::HashMap<
        rustman_application::domain::CredentialId,
        rustman_application::authentication::OAuthStatus,
    >,
    pub refreshable_oauth: std::collections::HashSet<rustman_application::domain::CredentialId>,
    pub pending_oauth: Option<rustman_application::domain::ExecutionId>,
    pub available_credentials: std::collections::HashSet<rustman_application::domain::CredentialId>,
    pub tls_profiles: Vec<rustman_application::domain::tls::TlsProfile>,
    pub network: rustman_application::domain::catalog::WorkspaceNetworkSettings,
    pub sidebar: SidebarSnapshot,
    pub response: ResponseSnapshot,
    pub status: StatusSnapshot,
    pub environments: Vec<EnvironmentItem>,
    pub selected_environment_id: Option<String>,
    pub history: Vec<HistoryItem>,
}

#[derive(Debug, Clone, Default)]
pub struct SidebarSnapshot {
    pub collections: Vec<CollectionItem>,
    pub root_requests: Vec<RequestItem>,
    pub selected_collection_id: Option<String>,
    pub requests: Vec<RequestItem>,
    pub selected_request_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ResponseSnapshot {
    pub binary: Option<rustman_application::http_execution::HttpBinaryBody>,
    pub http_attempt: Option<std::sync::Arc<rustman_application::http_execution::HttpAttemptInspection>>,
    pub raw_body: Option<String>,
    pub retention_notice: Option<&'static str>,
    pub status_code: Option<String>,
    pub duration: Option<String>,
    pub body: String,
    pub headers: Vec<(String, String)>,
    pub cookies: Option<String>,
    pub pre_request_console: Option<String>,
    pub post_request_console: Option<String>,
    pub test_results: Vec<ResponseTestResultSnapshot>,
    pub image: Option<ResponseImageSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseTestResultSnapshot {
    pub name: String,
    pub passed: bool,
    pub message: Option<String>,
}

impl From<rustman_application::script::ScriptTestResult> for ResponseTestResultSnapshot {
    fn from(result: rustman_application::script::ScriptTestResult) -> Self {
        Self {
            name: result.name,
            passed: result.passed,
            message: result.message,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResponseImageSnapshot {
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

#[derive(Debug, Clone, Default)]
pub struct StatusSnapshot {
    pub is_busy: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CollectionItem {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub requests: Vec<RequestItem>,
}

#[derive(Debug, Clone)]
pub struct RequestItem {
    pub id: String,
    pub name: String,
    pub definition: RequestDefinition,
    pub url: String,
    pub method: String,
    pub is_dirty: bool,
    pub is_pending: bool,
    pub params: Vec<KeyValueItem>,
    pub headers: Vec<KeyValueItem>,
    pub body: RequestBodyItem,
    pub auth: AuthorizationItem,
    pub pre_request_script: Option<String>,
    pub post_request_script: Option<String>,
    pub settings: RequestSettingsItem,
    pub ws_message_type: Option<String>,
    pub ws_message_content: Option<String>,
    pub ws_is_connected: bool,
    pub ws_messages: Vec<WsMessageItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestSettingsItem {
    pub use_config_proxy: bool,
    pub allow_redirects: bool,
    pub timeout_ms: u32,
    pub store_received_cookies: bool,
    pub pretty_print_response_content: bool,
    pub accept_invalid_certs: bool,
    pub accept_invalid_hostnames: bool,
}

impl Default for RequestSettingsItem {
    fn default() -> Self {
        Self::from(&RequestPolicy::default())
    }
}

impl From<&RequestPolicy> for RequestSettingsItem {
    fn from(settings: &RequestPolicy) -> Self {
        Self {
            use_config_proxy: settings.use_workspace_proxy,
            allow_redirects: settings.follow_redirects,
            timeout_ms: settings.timeout_ms,
            store_received_cookies: settings.store_received_cookies,
            pretty_print_response_content: settings.pretty_print_response,
            accept_invalid_certs: settings.accept_invalid_certificates,
            accept_invalid_hostnames: settings.accept_invalid_hostnames,
        }
    }
}

impl From<RequestSettingsItem> for RequestPolicy {
    fn from(settings: RequestSettingsItem) -> Self {
        Self {
            use_workspace_proxy: settings.use_config_proxy,
            follow_redirects: settings.allow_redirects,
            timeout_ms: settings.timeout_ms,
            store_received_cookies: settings.store_received_cookies,
            pretty_print_response: settings.pretty_print_response_content,
            accept_invalid_certificates: settings.accept_invalid_certs,
            accept_invalid_hostnames: settings.accept_invalid_hostnames,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AuthorizationItem {
    OAuth(rustman_application::domain::authentication::OAuthConfig),
    ApiKey(rustman_application::domain::authentication::ApiKeyAuth),
    #[default]
    None,
    Basic {
        username: String,
        password: String,
    },
    Bearer {
        token: String,
    },
}

impl std::fmt::Debug for AuthorizationItem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OAuth(_) => formatter.write_str("OAuth { .. }"),
            Self::ApiKey(_) => formatter.write_str("ApiKey { .. }"),
            Self::None => formatter.write_str("None"),
            Self::Basic { .. } => formatter.write_str("Basic { .. }"),
            Self::Bearer { .. } => formatter.write_str("Bearer { .. }"),
        }
    }
}

impl From<&Authorization> for AuthorizationItem {
    fn from(auth: &Authorization) -> Self {
        match auth {
            Authorization::OAuth(config) => Self::OAuth(config.clone()),
            Authorization::ApiKey(config) => Self::ApiKey(config.clone()),
            Authorization::None => Self::None,
            Authorization::Basic { username, password } => Self::Basic {
                username: username.clone(),
                password: password.clone(),
            },
            Authorization::Bearer { token } => Self::Bearer {
                token: token.clone(),
            },
        }
    }
}

impl From<AuthorizationItem> for Authorization {
    fn from(auth: AuthorizationItem) -> Self {
        match auth {
            AuthorizationItem::OAuth(config) => Self::OAuth(config),
            AuthorizationItem::ApiKey(config) => Self::ApiKey(config),
            AuthorizationItem::None => Self::None,
            AuthorizationItem::Basic { username, password } => Self::Basic { username, password },
            AuthorizationItem::Bearer { token } => Self::Bearer { token },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValueItem {
    pub key: String,
    pub value: String,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct EnvironmentItem {
    pub id: String,
    pub name: String,
    pub values: Vec<EnvironmentValueItem>,
}

#[derive(Debug, Clone)]
pub struct EnvironmentValueItem {
    pub id: String,
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestBodyItem {
    None,
    MultipartParts(Vec<MultipartPart>),
    Multipart(Vec<KeyValueItem>),
    Form(Vec<KeyValueItem>),
    File(String),
    Raw(String),
    Json(String),
    Xml(String),
    Html(String),
    Javascript(String),
}

impl From<&HttpBody> for RequestBodyItem {
    fn from(body: &HttpBody) -> Self {
        let rows = |items: &[InputRow]| {
            items
                .iter()
                .map(|item| KeyValueItem {
                    key: item.key.clone(),
                    value: item.value.clone(),
                    enabled: item.enabled,
                })
                .collect()
        };

        match body {
            HttpBody::None => Self::None,
            HttpBody::Multipart { parts } => Self::MultipartParts(parts.clone()),
            HttpBody::Form { rows: items } => Self::Form(rows(items)),
            HttpBody::File { path } => Self::File(path.clone()),
            HttpBody::Text {
                content,
                media_type,
            } => match media_type.as_deref() {
                Some("application/json") => Self::Json(content.clone()),
                Some("application/xml") | Some("text/xml") => Self::Xml(content.clone()),
                Some("text/html") => Self::Html(content.clone()),
                Some("application/javascript") | Some("text/javascript") => {
                    Self::Javascript(content.clone())
                }
                _ => Self::Raw(content.clone()),
            },
        }
    }
}

impl From<RequestBodyItem> for HttpBody {
    fn from(body: RequestBodyItem) -> Self {
        let rows = |items: Vec<KeyValueItem>| {
            items
                .into_iter()
                .map(|item| InputRow {
                    enabled: item.enabled,
                    key: item.key,
                    value: item.value,
                })
                .collect()
        };

        match body {
            RequestBodyItem::None => Self::None,
            RequestBodyItem::MultipartParts(parts) => Self::Multipart { parts },
            RequestBodyItem::Multipart(items) => Self::Multipart {
                parts: items
                    .into_iter()
                    .map(|item| MultipartPart {
                        enabled: item.enabled,
                        name: item.key,
                        value: PartValue::Text {
                            content: item.value,
                        },
                    })
                    .collect(),
            },
            RequestBodyItem::Form(items) => Self::Form { rows: rows(items) },
            RequestBodyItem::File(path) => Self::File { path },
            RequestBodyItem::Raw(content) => Self::Text {
                content,
                media_type: None,
            },
            RequestBodyItem::Json(content) => Self::Text {
                content,
                media_type: Some("application/json".into()),
            },
            RequestBodyItem::Xml(content) => Self::Text {
                content,
                media_type: Some("application/xml".into()),
            },
            RequestBodyItem::Html(content) => Self::Text {
                content,
                media_type: Some("text/html".into()),
            },
            RequestBodyItem::Javascript(content) => Self::Text {
                content,
                media_type: Some("application/javascript".into()),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct HistoryItem {
    pub id: String,
    pub method: String,
    pub url: String,
    pub status_code: Option<String>,
    pub duration: Option<String>,
    pub starred: bool,
    pub group: String,
}
