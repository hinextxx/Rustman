//! Request-script orchestration over an injected isolated worker port.

use std::collections::HashMap;

use rustman_domain::{
    catalog::{Environment, EnvironmentEntry},
    request::{
        Authorization, HttpBody, HttpMethod, InputRow, MultipartPart, PartValue,
        ProtocolDefinition, RequestDefinition, RequestPolicy, WebSocketPayload,
    },
    EnvironmentEntryId,
};
use rustman_script_api::{
    ScriptAuthorization, ScriptBody, ScriptConsoleEntry, ScriptConsoleLevel,
    ScriptEnvironmentEntry, ScriptExecutionError, ScriptExecutor, ScriptInput, ScriptKeyValue,
    ScriptMultipartPart, ScriptPartValue, ScriptPhase, ScriptRequest, ScriptRequestSettings,
    ScriptResponse, ScriptTestResult,
};
use tokio_util::sync::CancellationToken;

const MAX_SCRIPT_ROWS: usize = 4_096;
const MAX_SCRIPT_FIELD_BYTES: usize = 1024 * 1024;

pub struct PreRequestScriptResult {
    pub definition: RequestDefinition,
    pub environment_entries: Option<Vec<EnvironmentEntry>>,
    pub console: Option<String>,
}

pub struct PostRequestScriptResult {
    pub response: ScriptResponse,
    pub environment_entries: Option<Vec<EnvironmentEntry>>,
    pub console: Option<String>,
    pub tests: Vec<ScriptTestResult>,
}

#[derive(Debug, thiserror::Error)]
pub enum ScriptApplicationError {
    #[error(transparent)]
    Execution(#[from] ScriptExecutionError),
    #[error("Script produced an invalid request: {0}")]
    InvalidRequest(String),
    #[error("Script produced an invalid environment: {0}")]
    InvalidEnvironment(String),
    #[error("Scripts are not supported for this protocol")]
    UnsupportedProtocol,
}

pub async fn run_pre_request_script(
    executor: &dyn ScriptExecutor,
    definition: &RequestDefinition,
    environment: Option<&Environment>,
    cancellation: CancellationToken,
) -> Result<PreRequestScriptResult, ScriptApplicationError> {
    let source = match &definition.protocol {
        ProtocolDefinition::Http(http) => http.scripts.before.as_deref(),
        ProtocolDefinition::Websocket(websocket) => websocket.scripts.before.as_deref(),
        _ => return Err(ScriptApplicationError::UnsupportedProtocol),
    };
    let Some(source) = source.filter(|source| !source.trim().is_empty()) else {
        return Ok(PreRequestScriptResult {
            definition: definition.clone(),
            environment_entries: environment.map(|value| value.entries.clone()),
            console: None,
        });
    };
    let output = executor
        .execute(
            ScriptInput {
                phase: ScriptPhase::PreRequest,
                source: source.into(),
                request: Some(request_to_script(definition)?),
                response: None,
                environment: environment.map(environment_to_script),
            },
            cancellation,
        )
        .await?;
    let request = output.request.as_ref().ok_or_else(|| {
        ScriptApplicationError::InvalidRequest("Worker did not return the request".into())
    })?;
    Ok(PreRequestScriptResult {
        definition: script_to_request(definition, request)?,
        environment_entries: reconcile_environment(environment, output.environment.as_deref())?,
        console: console_text(&output.console),
    })
}

pub async fn run_post_request_script(
    executor: &dyn ScriptExecutor,
    source: Option<&str>,
    response: ScriptResponse,
    environment: Option<&Environment>,
    cancellation: CancellationToken,
) -> Result<PostRequestScriptResult, ScriptApplicationError> {
    let Some(source) = source.filter(|source| !source.trim().is_empty()) else {
        return Ok(PostRequestScriptResult {
            response,
            environment_entries: environment.map(|value| value.entries.clone()),
            console: None,
            tests: Vec::new(),
        });
    };
    let output = executor
        .execute(
            ScriptInput {
                phase: ScriptPhase::PostRequest,
                source: source.into(),
                request: None,
                response: Some(response),
                environment: environment.map(environment_to_script),
            },
            cancellation,
        )
        .await?;
    Ok(PostRequestScriptResult {
        response: output.response.ok_or_else(|| {
            ScriptApplicationError::InvalidRequest("Worker did not return the response".into())
        })?,
        environment_entries: reconcile_environment(environment, output.environment.as_deref())?,
        console: console_text(&output.console),
        tests: output.tests,
    })
}

pub fn clear_execution_scripts(definition: &mut RequestDefinition) {
    match &mut definition.protocol {
        ProtocolDefinition::Http(http) => http.scripts = Default::default(),
        ProtocolDefinition::Websocket(websocket) => websocket.scripts = Default::default(),
        ProtocolDefinition::Graphql(_)
        | ProtocolDefinition::Sse(_)
        | ProtocolDefinition::SocketIo(_)
        | ProtocolDefinition::Mqtt(_)
        | ProtocolDefinition::Tcp(_)
        | ProtocolDefinition::Udp(_)
        | ProtocolDefinition::Grpc(_) | ProtocolDefinition::Coap(_) | ProtocolDefinition::Redis(_) | ProtocolDefinition::Nats(_) | ProtocolDefinition::Serial(_) | ProtocolDefinition::Industrial(_) => {}
    }
}

fn request_to_script(
    definition: &RequestDefinition,
) -> Result<ScriptRequest, ScriptApplicationError> {
    let (method, url, parameters, headers, body, auth, policy) = match &definition.protocol {
        ProtocolDefinition::Http(http) => (
            method_name(http.method),
            &http.url,
            &http.parameters,
            &http.headers,
            body_to_script(&http.body),
            &http.auth,
            &http.policy,
        ),
        ProtocolDefinition::Websocket(websocket) => (
            "WS",
            &websocket.url,
            &websocket.parameters,
            &websocket.headers,
            websocket_body_to_script(&websocket.payload),
            &websocket.auth,
            &websocket.policy,
        ),
        _ => return Err(ScriptApplicationError::UnsupportedProtocol),
    };
    Ok(ScriptRequest {
        name: definition.name.clone(),
        method: method.into(),
        url: url.clone(),
        params: rows_to_script(parameters),
        headers: rows_to_script(headers),
        body,
        auth: auth_to_script(auth),
        variables: rows_to_script(&definition.variables),
        settings: settings_to_script(policy),
    })
}

fn script_to_request(
    original: &RequestDefinition,
    request: &ScriptRequest,
) -> Result<RequestDefinition, ScriptApplicationError> {
    validate_request(request)?;
    let protocol = match &original.protocol {
        ProtocolDefinition::Http(original_http) => {
            ProtocolDefinition::Http(rustman_domain::request::HttpDefinition {
                method: parse_method(&request.method)?,
                url: request.url.clone(),
                parameters: rows_from_script(&request.params),
                headers: rows_from_script(&request.headers),
                body: body_from_script(&request.body),
                auth: match &original_http.auth {
                    Authorization::ApiKey(_) | Authorization::OAuth(_) => {
                        original_http.auth.clone()
                    }
                    _ => auth_from_script(&request.auth),
                },
                scripts: original_http.scripts.clone(),
                tls_profile: original_http.tls_profile.clone(),
                policy: settings_from_script(&request.settings),
            })
        }
        ProtocolDefinition::Websocket(original_websocket) => {
            if request.method.trim() != "WS" {
                return Err(ScriptApplicationError::InvalidRequest(
                    "WebSocket scripts cannot change the request protocol".into(),
                ));
            }
            ProtocolDefinition::Websocket(rustman_domain::request::WebSocketDefinition {
                payload_encoding: original_websocket.payload_encoding,
                security: original_websocket.security.clone(),
                url: request.url.clone(),
                parameters: rows_from_script(&request.params),
                headers: rows_from_script(&request.headers),
                auth: auth_from_script(&request.auth),
                scripts: original_websocket.scripts.clone(),
                policy: settings_from_script(&request.settings),
                subprotocols: original_websocket.subprotocols.clone(),
                payload: websocket_body_from_script(&original_websocket.payload, &request.body)?,
            })
        }
        _ => return Err(ScriptApplicationError::UnsupportedProtocol),
    };
    let mut definition = RequestDefinition {
        name: request.name.clone(),
        protocol,
        variables: rows_from_script(&request.variables),
    };
    definition
        .validate_for_save()
        .map_err(|error| ScriptApplicationError::InvalidRequest(error.into()))?;
    clear_execution_scripts(&mut definition);
    Ok(definition)
}

fn validate_request(request: &ScriptRequest) -> Result<(), ScriptApplicationError> {
    let rows = request.params.len() + request.headers.len() + request.variables.len();
    if rows > MAX_SCRIPT_ROWS {
        return Err(ScriptApplicationError::InvalidRequest(
            "Too many request rows".into(),
        ));
    }
    for value in [&request.name, &request.method, &request.url] {
        if value.len() > MAX_SCRIPT_FIELD_BYTES {
            return Err(ScriptApplicationError::InvalidRequest(
                "A request field is too large".into(),
            ));
        }
    }
    Ok(())
}

fn environment_to_script(environment: &Environment) -> Vec<ScriptEnvironmentEntry> {
    environment
        .entries
        .iter()
        .map(|entry| ScriptEnvironmentEntry {
            key: entry.key.clone(),
            value: entry.value.clone(),
        })
        .collect()
}

fn reconcile_environment(
    environment: Option<&Environment>,
    output: Option<&[ScriptEnvironmentEntry]>,
) -> Result<Option<Vec<EnvironmentEntry>>, ScriptApplicationError> {
    let (Some(environment), Some(output)) = (environment, output) else {
        return Ok(None);
    };
    let existing = environment
        .entries
        .iter()
        .map(|entry| (entry.key.as_str(), entry))
        .collect::<HashMap<_, _>>();
    let mut entries = Vec::with_capacity(output.len());
    for value in output {
        let entry = existing.get(value.key.as_str());
        entries.push(EnvironmentEntry {
            id: entry.map_or_else(EnvironmentEntryId::new, |entry| entry.id),
            key: value.key.clone(),
            value: value.value.clone(),
            enabled: entry.is_none_or(|entry| entry.enabled),
        });
    }
    let candidate = Environment {
        entries: entries.clone(),
        ..environment.clone()
    };
    candidate
        .validate()
        .map_err(|error| ScriptApplicationError::InvalidEnvironment(error.into()))?;
    Ok(Some(entries))
}

fn console_text(entries: &[ScriptConsoleEntry]) -> Option<String> {
    let text = entries
        .iter()
        .map(|entry| match entry.level {
            ScriptConsoleLevel::Log => entry.message.clone(),
            ScriptConsoleLevel::Info => format!("[info] {}", entry.message),
            ScriptConsoleLevel::Warn => format!("[warn] {}", entry.message),
            ScriptConsoleLevel::Error => format!("[error] {}", entry.message),
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

fn rows_to_script(rows: &[InputRow]) -> Vec<ScriptKeyValue> {
    rows.iter()
        .map(|row| ScriptKeyValue {
            enabled: row.enabled,
            key: row.key.clone(),
            value: row.value.clone(),
        })
        .collect()
}

fn rows_from_script(rows: &[ScriptKeyValue]) -> Vec<InputRow> {
    rows.iter()
        .map(|row| InputRow {
            enabled: row.enabled,
            key: row.key.clone(),
            value: row.value.clone(),
        })
        .collect()
}

fn body_to_script(body: &HttpBody) -> ScriptBody {
    match body {
        HttpBody::None => ScriptBody::None,
        HttpBody::Text {
            content,
            media_type,
        } => ScriptBody::Text {
            content: content.clone(),
            media_type: media_type.clone(),
        },
        HttpBody::File { path } => ScriptBody::File { path: path.clone() },
        HttpBody::Form { rows } => ScriptBody::Form {
            rows: rows_to_script(rows),
        },
        HttpBody::Multipart { parts } => ScriptBody::Multipart {
            parts: parts
                .iter()
                .map(|part| ScriptMultipartPart {
                    enabled: part.enabled,
                    name: part.name.clone(),
                    value: match &part.value {
                        PartValue::Text { content } => ScriptPartValue::Text {
                            content: content.clone(),
                        },
                        PartValue::File { path, media_type } => ScriptPartValue::File {
                            path: path.clone(),
                            media_type: media_type.clone(),
                        },
                        PartValue::NamedFile { path, file_name, media_type } => ScriptPartValue::NamedFile {
                            path: path.clone(), file_name: file_name.clone(), media_type: media_type.clone(),
                        },
                    },
                })
                .collect(),
        },
    }
}

fn body_from_script(body: &ScriptBody) -> HttpBody {
    match body {
        ScriptBody::None => HttpBody::None,
        ScriptBody::Text {
            content,
            media_type,
        } => HttpBody::Text {
            content: content.clone(),
            media_type: media_type.clone(),
        },
        ScriptBody::File { path } => HttpBody::File { path: path.clone() },
        ScriptBody::Form { rows } => HttpBody::Form {
            rows: rows_from_script(rows),
        },
        ScriptBody::Multipart { parts } => HttpBody::Multipart {
            parts: parts
                .iter()
                .map(|part| MultipartPart {
                    enabled: part.enabled,
                    name: part.name.clone(),
                    value: match &part.value {
                        ScriptPartValue::Text { content } => PartValue::Text {
                            content: content.clone(),
                        },
                        ScriptPartValue::File { path, media_type } => PartValue::File {
                            path: path.clone(),
                            media_type: media_type.clone(),
                        },
                        ScriptPartValue::NamedFile { path, file_name, media_type } => PartValue::NamedFile {
                            path: path.clone(), file_name: file_name.clone(), media_type: media_type.clone(),
                        },
                    },
                })
                .collect(),
        },
    }
}

fn websocket_body_to_script(payload: &WebSocketPayload) -> ScriptBody {
    match payload {
        WebSocketPayload::Text { content } => ScriptBody::Text {
            content: content.clone(),
            media_type: Some("text/plain".into()),
        },
        WebSocketPayload::Binary { .. }
        | WebSocketPayload::Ping { .. }
        | WebSocketPayload::Pong { .. }
        | WebSocketPayload::Close { .. } => ScriptBody::None,
    }
}

fn websocket_body_from_script(
    original: &WebSocketPayload,
    body: &ScriptBody,
) -> Result<WebSocketPayload, ScriptApplicationError> {
    match original {
        WebSocketPayload::Text { .. } => match body {
            ScriptBody::Text { content, .. } => Ok(WebSocketPayload::Text {
                content: content.clone(),
            }),
            _ => Err(ScriptApplicationError::InvalidRequest(
                "WebSocket text payload scripts must keep a text body".into(),
            )),
        },
        WebSocketPayload::Binary { .. }
        | WebSocketPayload::Ping { .. }
        | WebSocketPayload::Pong { .. }
        | WebSocketPayload::Close { .. } => {
            if *body == ScriptBody::None {
                Ok(original.clone())
            } else {
                Err(ScriptApplicationError::InvalidRequest(
                    "Scripts cannot replace binary or control WebSocket payloads".into(),
                ))
            }
        }
    }
}

fn auth_to_script(auth: &Authorization) -> ScriptAuthorization {
    match auth {
        Authorization::ApiKey(_) | Authorization::OAuth(_) | Authorization::None => {
            ScriptAuthorization::None
        }
        Authorization::Basic { username, password } => ScriptAuthorization::Basic {
            username: username.clone(),
            password: password.clone(),
        },
        Authorization::Bearer { token } => ScriptAuthorization::Bearer {
            token: token.clone(),
        },
    }
}

fn auth_from_script(auth: &ScriptAuthorization) -> Authorization {
    match auth {
        ScriptAuthorization::None => Authorization::None,
        ScriptAuthorization::Basic { username, password } => Authorization::Basic {
            username: username.clone(),
            password: password.clone(),
        },
        ScriptAuthorization::Bearer { token } => Authorization::Bearer {
            token: token.clone(),
        },
    }
}

fn settings_to_script(settings: &RequestPolicy) -> ScriptRequestSettings {
    ScriptRequestSettings {
        use_workspace_proxy: settings.use_workspace_proxy,
        follow_redirects: settings.follow_redirects,
        timeout_ms: settings.timeout_ms,
        store_received_cookies: settings.store_received_cookies,
        pretty_print_response: settings.pretty_print_response,
        accept_invalid_certificates: settings.accept_invalid_certificates,
        accept_invalid_hostnames: settings.accept_invalid_hostnames,
    }
}

fn settings_from_script(settings: &ScriptRequestSettings) -> RequestPolicy {
    RequestPolicy {
        use_workspace_proxy: settings.use_workspace_proxy,
        follow_redirects: settings.follow_redirects,
        timeout_ms: settings.timeout_ms,
        store_received_cookies: settings.store_received_cookies,
        pretty_print_response: settings.pretty_print_response,
        accept_invalid_certificates: settings.accept_invalid_certificates,
        accept_invalid_hostnames: settings.accept_invalid_hostnames,
    }
}

fn method_name(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
        HttpMethod::Options => "OPTIONS",
        HttpMethod::Head => "HEAD",
        HttpMethod::Trace => "TRACE",
        HttpMethod::Connect => "CONNECT",
    }
}

fn parse_method(method: &str) -> Result<HttpMethod, ScriptApplicationError> {
    match method.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(HttpMethod::Get),
        "POST" => Ok(HttpMethod::Post),
        "PUT" => Ok(HttpMethod::Put),
        "PATCH" => Ok(HttpMethod::Patch),
        "DELETE" => Ok(HttpMethod::Delete),
        "OPTIONS" => Ok(HttpMethod::Options),
        "HEAD" => Ok(HttpMethod::Head),
        "TRACE" => Ok(HttpMethod::Trace),
        "CONNECT" => Ok(HttpMethod::Connect),
        _ => Err(ScriptApplicationError::InvalidRequest(
            "Unsupported HTTP method".into(),
        )),
    }
}
