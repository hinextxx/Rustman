//! Converts immutable saved input and a captured environment into transport-only values.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use rustman_domain::request::{
    Authorization, HttpBody, HttpDefinition, InputRow, PartValue, ProtocolDefinition,
    RequestDefinition, RequestPolicy, Scripts, WebSocketDefinition, WebSocketPayload,
};
use rustman_protocol_api::{
    HttpBodyPayload, HttpConnectionConfig, HttpMultipartPart, ProtocolConfig, ProtocolOperation,
    WebSocketConnectionConfig, WebSocketMessage,
};
use url::Url;

use crate::environment::{TemplateContext, TemplateError};

const MAX_HTTP_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_WEBSOCKET_MESSAGE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_ARTIFACT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_MULTIPART_BYTES: u64 = 64 * 1024 * 1024;

mod inspection;
pub use inspection::{inspect_http_context, HttpRequestContext};

#[derive(Clone)]
pub struct PreparedRequest {
    pub config: ProtocolConfig,
    pub operation: ProtocolOperation,
}

#[derive(Clone, Default)]
pub struct PreparationOptions {
    pub authentication: crate::authentication::AuthenticationSession,
    pub tls_profiles: Vec<rustman_domain::tls::TlsProfile>,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
}

impl std::fmt::Debug for PreparedRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreparedRequest")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PreparationError {
    #[error("{0}")]
    Authentication(String),
    #[error("{0}")]
    Tls(String),
    #[error(transparent)]
    Template(#[from] TemplateError),
    #[error("Invalid request URL: {0}")]
    InvalidUrl(String),
    #[error("Request scripts require the isolated native script worker")]
    ScriptsUnavailable,
    #[error("File and multipart bodies require the native artifact service")]
    ArtifactServiceUnavailable,
    #[error(transparent)]
    Artifact(#[from] ArtifactError),
    #[error("Prepared request body exceeds the native transport limit")]
    BodyLimit,
    #[error("Multipart filename must be a nonempty filename without path separators or control characters")]
    InvalidMultipartFileName,
    #[error("No workspace proxy is configured for this URL scheme; disable Use configured proxy")]
    ProxyUnavailable,
    #[error("{0} requests are not prepared by this native execution path")]
    UnsupportedProtocol(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArtifactError {
    #[error("The request artifact is unavailable")]
    Unavailable,
    #[error("The request artifact exceeds the {max_bytes}-byte limit")]
    TooLarge { max_bytes: u64 },
    #[error("The request artifact changed while reading; retry with a stable file")]
    Changed,
}

pub struct Artifact {
    pub file_name: String,
    pub bytes: Vec<u8>,
}

#[async_trait::async_trait]
pub trait ArtifactReader: Send + Sync {
    async fn read(&self, path: &str, max_bytes: u64) -> Result<Artifact, ArtifactError>;
}

pub fn prepare_request(
    definition: &RequestDefinition,
    environment: TemplateContext,
) -> Result<PreparedRequest, PreparationError> {
    let context = environment.with_precedence(
        definition
            .variables
            .iter()
            .filter(|row| row.enabled)
            .map(|row| (row.key.as_str(), row.value.as_str())),
    );
    match &definition.protocol {
        ProtocolDefinition::Http(http) => {
            prepare_http(http, &context, &PreparationOptions::default())
        }
        ProtocolDefinition::Websocket(websocket) if websocket.security.is_default() => {
            prepare_websocket(websocket, &context)
        }
        ProtocolDefinition::Websocket(_) => Err(PreparationError::Authentication(
            "WebSocket security requires asynchronous application preparation".into(),
        )),
        ProtocolDefinition::Graphql(_) => Err(PreparationError::UnsupportedProtocol("GraphQL")),
        ProtocolDefinition::Sse(_) => Err(PreparationError::UnsupportedProtocol("SSE")),
        ProtocolDefinition::SocketIo(_) => Err(PreparationError::UnsupportedProtocol("Socket.IO")),
        ProtocolDefinition::Mqtt(_) => Err(PreparationError::UnsupportedProtocol("MQTT")),
        ProtocolDefinition::Tcp(_) => Err(PreparationError::UnsupportedProtocol("TCP")),
        ProtocolDefinition::Udp(_) => Err(PreparationError::UnsupportedProtocol("UDP")),
        ProtocolDefinition::Grpc(_) => Err(PreparationError::UnsupportedProtocol("gRPC")),
        ProtocolDefinition::Serial(_) => Err(PreparationError::UnsupportedProtocol("Serial")),
        ProtocolDefinition::Industrial(_) => Err(PreparationError::UnsupportedProtocol("Industrial")),
        ProtocolDefinition::Coap(_) => Err(PreparationError::UnsupportedProtocol("CoAP")),
        ProtocolDefinition::Nats(_) => Err(PreparationError::UnsupportedProtocol("NATS")),
        ProtocolDefinition::Redis(_) => Err(PreparationError::UnsupportedProtocol("Redis")),
    }
}

pub async fn prepare_request_with_artifacts(
    definition: &RequestDefinition,
    environment: TemplateContext,
    artifacts: &dyn ArtifactReader,
) -> Result<PreparedRequest, PreparationError> {
    prepare_request_with_options(
        definition,
        environment,
        artifacts,
        &PreparationOptions::default(),
    )
    .await
}

pub async fn prepare_request_with_options(
    definition: &RequestDefinition,
    environment: TemplateContext,
    artifacts: &dyn ArtifactReader,
    options: &PreparationOptions,
) -> Result<PreparedRequest, PreparationError> {
    let context = request_context(definition, environment);
    match &definition.protocol {
        ProtocolDefinition::Http(http) => {
            prepare_http_with_artifacts(http, &context, artifacts, options).await
        }
        ProtocolDefinition::Websocket(websocket) => {
            let mut input = websocket.clone();
            if input.security.authentication.is_some() {
                input.auth = Authorization::None;
            }
            let mut prepared = prepare_websocket(&input, &context)?;
            let ProtocolConfig::WebSocket(config) = &mut prepared.config else {
                unreachable!()
            };
            let secure = crate::http_security::prepare_websocket(
                &input.security,
                &config.url,
                std::mem::take(&mut config.headers),
                &context,
                options,
                artifacts,
            )
            .await?;
            config.url = secure.url;
            config.headers = secure.headers;
            config.security = secure.transport;
            Ok(prepared)
        }
        ProtocolDefinition::Graphql(_) => Err(PreparationError::UnsupportedProtocol("GraphQL")),
        ProtocolDefinition::Sse(_) => Err(PreparationError::UnsupportedProtocol("SSE")),
        ProtocolDefinition::SocketIo(_) => Err(PreparationError::UnsupportedProtocol("Socket.IO")),
        ProtocolDefinition::Mqtt(_) => Err(PreparationError::UnsupportedProtocol("MQTT")),
        ProtocolDefinition::Tcp(_) => Err(PreparationError::UnsupportedProtocol("TCP")),
        ProtocolDefinition::Udp(_) => Err(PreparationError::UnsupportedProtocol("UDP")),
        ProtocolDefinition::Grpc(_) => Err(PreparationError::UnsupportedProtocol("gRPC")),
        ProtocolDefinition::Serial(_) => Err(PreparationError::UnsupportedProtocol("Serial")),
        ProtocolDefinition::Industrial(_) => Err(PreparationError::UnsupportedProtocol("Industrial")),
        ProtocolDefinition::Coap(_) => Err(PreparationError::UnsupportedProtocol("CoAP")),
        ProtocolDefinition::Nats(_) => Err(PreparationError::UnsupportedProtocol("NATS")),
        ProtocolDefinition::Redis(_) => Err(PreparationError::UnsupportedProtocol("Redis")),
    }
}

/// Resolves an HTTP request for code generation without executing its scripts.
pub async fn prepare_request_for_export(
    definition: &RequestDefinition,
    environment: TemplateContext,
    artifacts: &dyn ArtifactReader,
    options: &PreparationOptions,
) -> Result<PreparedRequest, PreparationError> {
    let mut definition = definition.clone();
    match &mut definition.protocol {
        ProtocolDefinition::Http(http) => {
            if matches!(
                http.auth,
                Authorization::ApiKey(_) | Authorization::OAuth(_)
            ) {
                return Err(PreparationError::Authentication(
                    "Session authentication is excluded from code export".into(),
                ));
            }
            if http.tls_profile.is_some() {
                return Err(PreparationError::Tls("Code export does not support TLS profiles yet; certificate settings would be lost".into()));
            }
            http.scripts = Scripts::default();
        }
        _ => return Err(PreparationError::UnsupportedProtocol("non-HTTP")),
    }
    prepare_request_with_options(&definition, environment, artifacts, options).await
}

fn request_context(
    definition: &RequestDefinition,
    environment: TemplateContext,
) -> TemplateContext {
    environment.with_precedence(
        definition
            .variables
            .iter()
            .filter(|row| row.enabled)
            .map(|row| (row.key.as_str(), row.value.as_str())),
    )
}

fn prepare_http(
    http: &HttpDefinition,
    context: &TemplateContext,
    options: &PreparationOptions,
) -> Result<PreparedRequest, PreparationError> {
    if http.tls_profile.is_some() {
        return Err(PreparationError::Tls(
            "TLS profiles require native artifact preparation".into(),
        ));
    }
    validate_policy(&http.policy, &http.scripts)?;
    let mut url = resolved_url(context, &http.url, "HTTP")?;
    validate_proxy_selection(&http.policy, url.scheme(), options)?;
    append_query(&mut url, &http.parameters, context)?;
    let mut headers = resolved_headers(&http.headers, context)?;
    apply_http_authorization(&mut url, &mut headers, &http.auth, context, options)?;
    let body = resolved_http_body(&http.body, &mut headers, context)?;
    Ok(prepared_http(http, url, headers, body, options))
}

async fn prepare_http_with_artifacts(
    http: &HttpDefinition,
    context: &TemplateContext,
    artifacts: &dyn ArtifactReader,
    options: &PreparationOptions,
) -> Result<PreparedRequest, PreparationError> {
    validate_policy(&http.policy, &http.scripts)?;
    let mut url = resolved_url(context, &http.url, "HTTP")?;
    validate_proxy_selection(&http.policy, url.scheme(), options)?;
    append_query(&mut url, &http.parameters, context)?;
    let mut headers = resolved_headers(&http.headers, context)?;
    apply_http_authorization(&mut url, &mut headers, &http.auth, context, options)?;
    let body =
        resolved_http_body_with_artifacts(&http.body, &mut headers, context, artifacts).await?;
    let tls = if let Some(selection) = &http.tls_profile {
        if http.policy.accept_invalid_certificates || http.policy.accept_invalid_hostnames {
            return Err(PreparationError::Tls(
                "Disable insecure TLS options before selecting a certificate profile".into(),
            ));
        }
        Some(crate::tls::prepare_tls(selection, url.as_str(), options, artifacts).await?)
    } else {
        None
    };
    let mut request = prepared_http(http, url, headers, body, options);
    if let ProtocolConfig::Http(config) = &mut request.config {
        config.tls = tls;
    }
    Ok(request)
}

fn validate_proxy_selection(
    policy: &RequestPolicy,
    scheme: &str,
    options: &PreparationOptions,
) -> Result<(), PreparationError> {
    let proxy = if scheme == "https" {
        &options.https_proxy
    } else {
        &options.http_proxy
    };
    if policy.use_workspace_proxy && proxy.as_deref().is_none_or(|value| value.trim().is_empty()) {
        return Err(PreparationError::ProxyUnavailable);
    }
    Ok(())
}

fn prepared_http(
    http: &HttpDefinition,
    url: Url,
    headers: Vec<(String, String)>,
    body: HttpBodyPayload,
    options: &PreparationOptions,
) -> PreparedRequest {
    PreparedRequest {
        config: ProtocolConfig::Http(HttpConnectionConfig {
            tls: None,
            follow_redirects: http.policy.follow_redirects
                && !matches!(
                    http.auth,
                    Authorization::ApiKey(_) | Authorization::OAuth(_)
                ),
            timeout_ms: http.policy.timeout_ms,
            store_received_cookies: http.policy.store_received_cookies,
            http_proxy: if http.policy.use_workspace_proxy {
                options.http_proxy.clone()
            } else {
                None
            },
            https_proxy: if http.policy.use_workspace_proxy {
                options.https_proxy.clone()
            } else {
                None
            },
            accept_invalid_certificates: http.policy.accept_invalid_certificates,
            accept_invalid_hostnames: http.policy.accept_invalid_hostnames,
            max_response_bytes: MAX_HTTP_RESPONSE_BYTES,
        }),
        operation: ProtocolOperation::HttpRequest {
            method: http.method,
            url: url.into(),
            headers,
            body,
        },
    }
}

fn prepare_websocket(
    websocket: &WebSocketDefinition,
    context: &TemplateContext,
) -> Result<PreparedRequest, PreparationError> {
    if websocket.policy.use_workspace_proxy {
        return Err(PreparationError::Authentication(
            "WebSocket proxies are not supported; choose direct transport".into(),
        ));
    }
    validate_policy(&websocket.policy, &websocket.scripts)?;
    let mut url = resolved_url(context, &websocket.url, "WebSocket")?;
    append_query(&mut url, &websocket.parameters, context)?;
    let mut headers = resolved_headers(&websocket.headers, context)?;
    apply_authorization(&mut headers, &websocket.auth, context)?;
    let subprotocols = websocket
        .subprotocols
        .iter()
        .filter(|value| value.enabled && !value.value.trim().is_empty())
        .map(|value| context.resolve(&value.value))
        .collect::<Result<Vec<_>, _>>()?;
    let message = match &websocket.payload {
        WebSocketPayload::Text { content } => WebSocketMessage::Text(context.resolve(content)?),
        WebSocketPayload::Binary { bytes } => WebSocketMessage::Binary(bytes.clone()),
        WebSocketPayload::Ping { bytes } => WebSocketMessage::Ping(bytes.clone()),
        WebSocketPayload::Pong { bytes } => WebSocketMessage::Pong(bytes.clone()),
        WebSocketPayload::Close { code, reason } => WebSocketMessage::Close {
            code: *code,
            reason: context.resolve(reason)?,
        },
    };
    Ok(PreparedRequest {
        config: ProtocolConfig::WebSocket(WebSocketConnectionConfig {
            security: Default::default(),
            url: url.into(),
            headers,
            subprotocols,
            timeout_ms: websocket.policy.timeout_ms,
            accept_invalid_certificates: websocket.policy.accept_invalid_certificates,
            accept_invalid_hostnames: websocket.policy.accept_invalid_hostnames,
            max_message_bytes: MAX_WEBSOCKET_MESSAGE_BYTES,
        }),
        operation: ProtocolOperation::WebSocketSend { message },
    })
}

fn validate_policy(_policy: &RequestPolicy, scripts: &Scripts) -> Result<(), PreparationError> {
    if scripts
        .before
        .as_deref()
        .is_some_and(|script| !script.trim().is_empty())
        || scripts
            .after
            .as_deref()
            .is_some_and(|script| !script.trim().is_empty())
    {
        return Err(PreparationError::ScriptsUnavailable);
    }
    Ok(())
}

fn resolved_url(
    context: &TemplateContext,
    input: &str,
    protocol: &str,
) -> Result<Url, PreparationError> {
    let resolved = context.resolve(input)?;
    Url::parse(resolved.trim())
        .map_err(|error| PreparationError::InvalidUrl(format!("Invalid {protocol} URL: {error}")))
}

fn append_query(
    url: &mut Url,
    rows: &[InputRow],
    context: &TemplateContext,
) -> Result<(), PreparationError> {
    for row in rows
        .iter()
        .filter(|row| row.enabled && !row.key.trim().is_empty())
    {
        let key = context.resolve(&row.key)?;
        let value = context.resolve(&row.value)?;
        url.query_pairs_mut().append_pair(&key, &value);
    }
    Ok(())
}

fn resolved_headers(
    rows: &[InputRow],
    context: &TemplateContext,
) -> Result<Vec<(String, String)>, PreparationError> {
    rows.iter()
        .filter(|row| row.enabled && !row.key.trim().is_empty())
        .map(|row| Ok((context.resolve(&row.key)?, context.resolve(&row.value)?)))
        .collect()
}

fn apply_http_authorization(
    url: &mut Url,
    headers: &mut Vec<(String, String)>,
    auth: &Authorization,
    context: &TemplateContext,
    options: &PreparationOptions,
) -> Result<(), PreparationError> {
    if let Authorization::ApiKey(config) = auth {
        options
            .authentication
            .apply_api_key(config, context, url, headers)
    } else if let Authorization::OAuth(config) = auth {
        options
            .authentication
            .apply_oauth(config, context, url, headers)
    } else {
        apply_authorization(headers, auth, context)
    }
}

fn apply_authorization(
    headers: &mut Vec<(String, String)>,
    authorization: &Authorization,
    context: &TemplateContext,
) -> Result<(), PreparationError> {
    let value = match authorization {
        Authorization::ApiKey(_) | Authorization::OAuth(_) => {
            return Err(PreparationError::Authentication(
                "API key authentication requires the REST preparation path".into(),
            ))
        }
        Authorization::None => return Ok(()),
        Authorization::Basic { username, password } => {
            let credentials = format!(
                "{}:{}",
                context.resolve(username)?,
                context.resolve(password)?
            );
            format!("Basic {}", BASE64.encode(credentials))
        }
        Authorization::Bearer { token } => format!("Bearer {}", context.resolve(token)?),
    };
    headers.retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
    headers.push(("Authorization".into(), value));
    Ok(())
}

fn resolved_http_body(
    body: &HttpBody,
    headers: &mut Vec<(String, String)>,
    context: &TemplateContext,
) -> Result<HttpBodyPayload, PreparationError> {
    match body {
        HttpBody::None => Ok(HttpBodyPayload::Bytes(Vec::new())),
        HttpBody::Text {
            content,
            media_type,
        } => {
            if let Some(media_type) = media_type {
                set_default_content_type(headers, context.resolve(media_type)?);
            }
            Ok(HttpBodyPayload::Bytes(
                context.resolve(content)?.into_bytes(),
            ))
        }
        HttpBody::Form { rows } => {
            let mut serializer = url::form_urlencoded::Serializer::new(String::new());
            for row in rows
                .iter()
                .filter(|row| row.enabled && !row.key.trim().is_empty())
            {
                serializer.append_pair(&context.resolve(&row.key)?, &context.resolve(&row.value)?);
            }
            set_default_content_type(headers, "application/x-www-form-urlencoded".into());
            Ok(HttpBodyPayload::Bytes(serializer.finish().into_bytes()))
        }
        HttpBody::File { .. } | HttpBody::Multipart { .. } => {
            Err(PreparationError::ArtifactServiceUnavailable)
        }
    }
}

async fn resolved_http_body_with_artifacts(
    body: &HttpBody,
    headers: &mut Vec<(String, String)>,
    context: &TemplateContext,
    artifacts: &dyn ArtifactReader,
) -> Result<HttpBodyPayload, PreparationError> {
    match body {
        HttpBody::File { path } => {
            let path = context.resolve(path)?;
            let artifact = artifacts.read(&path, MAX_ARTIFACT_BYTES).await?;
            set_default_content_type(headers, "application/octet-stream".into());
            Ok(HttpBodyPayload::Bytes(artifact.bytes))
        }
        HttpBody::Multipart { parts } => {
            headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
            let mut total = 0_u64;
            let mut prepared = Vec::new();
            for part in parts.iter().filter(|part| part.enabled) {
                let name = context.resolve(&part.name)?;
                if name.trim().is_empty() {
                    return Err(PreparationError::Artifact(ArtifactError::Unavailable));
                }
                let (file_name, media_type, data) = match &part.value {
                    PartValue::Text { content } => {
                        (None, None, context.resolve(content)?.into_bytes())
                    }
                    PartValue::File { path, media_type }
                    | PartValue::NamedFile { path, media_type, .. } => {
                        let path = context.resolve(path)?;
                        let media_type = media_type
                            .as_deref()
                            .map(|value| context.resolve(value))
                            .transpose()?;
                        let file_name = match &part.value {
                            PartValue::NamedFile { file_name, .. } => {
                                let name = context.resolve(file_name)?;
                                if name.trim().is_empty() || name.chars().any(|c| c.is_control() || c == '/' || c == '\\') {
                                    return Err(PreparationError::InvalidMultipartFileName);
                                }
                                Some(name)
                            }
                            _ => None,
                        };
                        let remaining = MAX_MULTIPART_BYTES.saturating_sub(total);
                        let artifact = artifacts.read(&path, MAX_ARTIFACT_BYTES.min(remaining)).await?;
                        let file_name = file_name.unwrap_or(artifact.file_name);
                        (Some(file_name), media_type, artifact.bytes)
                    }
                };
                total = total
                    .checked_add(u64::try_from(data.len()).unwrap_or(u64::MAX))
                    .ok_or(PreparationError::BodyLimit)?;
                if total > MAX_MULTIPART_BYTES {
                    return Err(PreparationError::BodyLimit);
                }
                prepared.push(HttpMultipartPart {
                    name,
                    file_name,
                    media_type,
                    data,
                });
            }
            Ok(HttpBodyPayload::Multipart(prepared))
        }
        _ => resolved_http_body(body, headers, context),
    }
}

fn set_default_content_type(headers: &mut Vec<(String, String)>, value: String) {
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
    {
        headers.push(("Content-Type".into(), value));
    }
}
