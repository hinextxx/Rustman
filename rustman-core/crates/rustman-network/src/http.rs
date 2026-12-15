use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::headers::header_map;
use async_trait::async_trait;
use futures_util::StreamExt;
use tokio::sync::mpsc;

use super::state_events::{emit_connection_state, try_emit_connection_state};
use rustman_protocol_api::endpoint::validate_http_endpoint;
use rustman_protocol_api::{
    ConnectionState, HttpBodyPayload, HttpConnectionConfig, HttpMethod, HttpMultipartPart,
    ProtocolAdapter, ProtocolConfig, ProtocolError, ProtocolEvent, ProtocolKind, ProtocolOperation,
    SessionId,
};

const MAX_CONFIGURED_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

struct HttpSession {
    client: reqwest::Client,
    max_response_bytes: u64,
    tls_origin: Option<String>,
}

mod cookies;
pub use cookies::HttpCookieStore;

pub struct HttpAdapter {
    sessions: HashMap<SessionId, HttpSession>,
    cookies: HttpCookieStore,
}

impl Default for HttpAdapter {
    fn default() -> Self {
        Self::with_cookie_store(HttpCookieStore::default())
    }
}

impl HttpAdapter {
    pub fn with_cookie_store(cookies: HttpCookieStore) -> Self {
        Self {
            sessions: HashMap::new(),
            cookies,
        }
    }
}

#[async_trait]
impl ProtocolAdapter for HttpAdapter {
    fn kind(&self) -> ProtocolKind {
        ProtocolKind::Http
    }

    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        let ProtocolConfig::Http(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "Adapter configuration mismatch".into(),
            ));
        };
        validate_http_connection_config(config)
    }

    fn validate_operation(&self, operation: &ProtocolOperation) -> Result<(), ProtocolError> {
        let ProtocolOperation::HttpRequest { url, headers, .. } = operation else {
            return Err(ProtocolError::InvalidConfiguration(
                "HTTP adapter received a non-HTTP operation".into(),
            ));
        };
        validate_http_endpoint(url)?;
        validate_headers(headers)
    }

    async fn connect(
        &mut self,
        session_id: SessionId,
        config: ProtocolConfig,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        crate::install_tls_provider();
        if self.sessions.contains_key(&session_id) {
            return Err(ProtocolError::SessionAlreadyExists(
                session_id.as_str().to_string(),
            ));
        }
        let ProtocolConfig::Http(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "HTTP adapter received a non-HTTP configuration".into(),
            ));
        };
        validate_http_connection_config(&config)?;
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Http,
            ConnectionState::Connecting,
        )
        .await;

        let tls_origin = config.tls.as_ref().map(|tls| tls.origin.clone());
        let redirect = crate::http_tls::redirect_policy(config.follow_redirects, tls_origin.clone());
        let mut client = reqwest::Client::builder()
            .no_proxy()
            .redirect(redirect)
            .timeout(Duration::from_millis(u64::from(config.timeout_ms)))
            .danger_accept_invalid_certs(config.accept_invalid_certificates)
            .danger_accept_invalid_hostnames(config.accept_invalid_hostnames);
        if let Some(tls) = &config.tls {
            client = crate::http_tls::configure(client, tls)?;
        }
        if config.store_received_cookies {
            client = client.cookie_provider(self.cookies.0.clone());
        }
        if let Some(proxy) = config.http_proxy.as_deref() {
            client = client.proxy(
                reqwest::Proxy::http(proxy)
                    .map_err(|_| ProtocolError::InvalidConfiguration("Invalid HTTP proxy endpoint".into()))?,
            );
        }
        if let Some(proxy) = config.https_proxy.as_deref() {
            client = client.proxy(
                reqwest::Proxy::https(proxy)
                    .map_err(|_| ProtocolError::InvalidConfiguration("Invalid HTTPS proxy endpoint".into()))?,
            );
        }
        let client = client
            .build()
            .map_err(|error| ProtocolError::Transport(error.to_string()))?;
        self.sessions.insert(
            session_id.clone(),
            HttpSession {
                client,
                max_response_bytes: config.max_response_bytes,
                tls_origin,
            },
        );
        emit_connection_state(
            &events,
            session_id,
            ProtocolKind::Http,
            ConnectionState::Connected,
        )
        .await;
        Ok(())
    }

    async fn disconnect(
        &mut self,
        session_id: &SessionId,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        if self.sessions.remove(session_id).is_none() {
            return Err(ProtocolError::SessionNotFound(
                session_id.as_str().to_string(),
            ));
        }
        try_emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Http,
            ConnectionState::Disconnecting,
        );
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Http,
            ConnectionState::Disconnected,
        )
        .await;
        Ok(())
    }

    async fn execute(
        &mut self,
        session_id: &SessionId,
        operation: ProtocolOperation,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        let session = self
            .sessions
            .get(session_id)
            .ok_or_else(|| ProtocolError::SessionNotFound(session_id.as_str().to_string()))?;
        let ProtocolOperation::HttpRequest {
            method,
            url,
            headers,
            body,
        } = operation
        else {
            return Err(ProtocolError::InvalidConfiguration(
                "HTTP adapter received a non-HTTP operation".into(),
            ));
        };
        validate_http_endpoint(&url)?;
        if session.tls_origin.as_ref().is_some_and(|origin| !rustman_protocol_api::matches_tls_origin(origin, &url)) {
            return Err(ProtocolError::InvalidConfiguration("Request leaves the selected TLS profile origin".into()));
        }
        let headers = header_map(&headers)?;
        let started = Instant::now();
        let request = session
            .client
            .request(reqwest_method(method), url)
            .headers(headers);
        let request = match body {
            HttpBodyPayload::Bytes(body) => request.body(body),
            HttpBodyPayload::Multipart(parts) => request.multipart(multipart_form(parts)?),
        };
        let response = request.send().await.map_err(http_transport_error)?;
        let status = response.status();
        let response_headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_string(),
                    value.to_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let body = bounded_body(response, session.max_response_bytes).await?;
        let elapsed = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
        events
            .send(ProtocolEvent::ResponseReceived {
                session_id: session_id.clone(),
                kind: ProtocolKind::Http,
                status_code: status.as_u16(),
                status_text: status.canonical_reason().unwrap_or_default().to_string(),
                headers: response_headers,
                body,
                duration_ms: elapsed,
            })
            .await
            .map_err(|_| ProtocolError::RuntimeUnavailable)
    }

    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError> {
        let sessions = self.sessions.keys().cloned().collect::<Vec<_>>();
        for session_id in sessions {
            self.disconnect(&session_id, events.clone()).await?;
        }
        Ok(())
    }
}

fn multipart_form(
    parts: Vec<HttpMultipartPart>,
) -> Result<reqwest::multipart::Form, ProtocolError> {
    let mut form = reqwest::multipart::Form::new();
    for part in parts {
        if part.name.trim().is_empty() {
            return Err(ProtocolError::InvalidConfiguration(
                "Multipart field name cannot be empty".into(),
            ));
        }
        let mut request_part = reqwest::multipart::Part::bytes(part.data);
        if let Some(file_name) = part.file_name {
            request_part = request_part.file_name(file_name);
        }
        if let Some(media_type) = part.media_type {
            request_part = request_part.mime_str(&media_type).map_err(|error| {
                ProtocolError::InvalidConfiguration(format!(
                    "Invalid multipart media type: {error}"
                ))
            })?;
        }
        form = form.part(part.name, request_part);
    }
    Ok(form)
}

fn validate_http_connection_config(config: &HttpConnectionConfig) -> Result<(), ProtocolError> {
    if let Some(tls) = &config.tls {
        if config.accept_invalid_certificates || config.accept_invalid_hostnames {
            return Err(ProtocolError::InvalidConfiguration("TLS profiles cannot bypass certificate or hostname verification".into()));
        }
        if tls.client_key_pem.is_some() && (config.http_proxy.is_some() || config.https_proxy.is_some()) {
            return Err(ProtocolError::InvalidConfiguration("Client certificate profiles do not support proxies yet".into()));
        }
        crate::http_tls::validate_http_tls(tls)?;
    }
    if config.timeout_ms == 0 {
        return Err(ProtocolError::InvalidConfiguration(
            "HTTP timeout must be greater than zero".into(),
        ));
    }
    if !(1..=MAX_CONFIGURED_RESPONSE_BYTES).contains(&config.max_response_bytes) {
        return Err(ProtocolError::InvalidConfiguration(format!(
            "HTTP response limit must be between 1 byte and {MAX_CONFIGURED_RESPONSE_BYTES} bytes"
        )));
    }
    Ok(())
}

fn validate_headers(headers: &[(String, String)]) -> Result<(), ProtocolError> {
    let _ = header_map(headers)?;
    Ok(())
}

const fn reqwest_method(method: HttpMethod) -> reqwest::Method {
    match method {
        HttpMethod::Get => reqwest::Method::GET,
        HttpMethod::Post => reqwest::Method::POST,
        HttpMethod::Put => reqwest::Method::PUT,
        HttpMethod::Patch => reqwest::Method::PATCH,
        HttpMethod::Delete => reqwest::Method::DELETE,
        HttpMethod::Options => reqwest::Method::OPTIONS,
        HttpMethod::Head => reqwest::Method::HEAD,
        HttpMethod::Trace => reqwest::Method::TRACE,
        HttpMethod::Connect => reqwest::Method::CONNECT,
    }
}

async fn bounded_body(
    response: reqwest::Response,
    max_bytes: u64,
) -> Result<Vec<u8>, ProtocolError> {
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes)
    {
        return Err(ProtocolError::Transport(format!(
            "HTTP response exceeded the {max_bytes}-byte limit"
        )));
    }
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(http_transport_error)?;
        let next_len = body.len().saturating_add(chunk.len());
        if u64::try_from(next_len).unwrap_or(u64::MAX) > max_bytes {
            return Err(ProtocolError::Transport(format!(
                "HTTP response exceeded the {max_bytes}-byte limit"
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn http_transport_error(error: reqwest::Error) -> ProtocolError {
    if error.is_timeout() {
        ProtocolError::Transport("HTTP request timed out".into())
    } else {
        ProtocolError::Transport(crate::diagnostics::http_error_message(error))
    }
}
