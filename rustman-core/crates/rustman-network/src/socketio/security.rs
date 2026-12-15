use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustman_protocol_api::{HttpSecurityConfig, ProtocolError};
use sioc::prelude::WebSocketStream;
use tokio_tungstenite::{Connector, tungstenite::{Error, client::IntoClientRequest, http::{HeaderName, HeaderValue}}};
use url::Url;

pub(super) const REVOKED: &str = "Session credentials expired, changed or cleared; authorize and reconnect";

pub(super) fn validate(security: &HttpSecurityConfig, endpoint: &str) -> Result<(), ProtocolError> {
    security.validate_credentials()?;
    if security.http_proxy.is_some() || security.https_proxy.is_some() {
        return Err(ProtocolError::InvalidConfiguration("Socket.IO proxies are not supported; choose direct transport".into()));
    }
    if let Some(tls) = &security.tls {
        if !rustman_protocol_api::matches_tls_scope(&tls.origin, endpoint) {
            return Err(ProtocolError::InvalidConfiguration("Socket.IO TLS profile does not match the secure handshake origin".into()));
        }
        crate::http_tls::validate_tls_material(tls)?;
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct SecureConnector {
    security: HttpSecurityConfig,
    failure: Arc<Mutex<Option<(&'static str, bool)>>>,
}

impl SecureConnector {
    pub fn new(security: HttpSecurityConfig) -> Self {
        Self { security, failure: Default::default() }
    }

    pub fn failure(&self) -> Option<(&'static str, bool)> {
        self.failure.lock().ok().and_then(|mut failure| failure.take())
    }

    pub async fn connect(&self, url: Url, headers: Vec<(HeaderName, HeaderValue)>) -> Result<WebSocketStream, Error> {
        let result = self.connect_inner(url, headers).await;
        if let Err(error) = &result {
            if let Ok(mut failure) = self.failure.lock() { *failure = Some(classify(error)); }
        }
        result
    }

    async fn connect_inner(&self, url: Url, headers: Vec<(HeaderName, HeaderValue)>) -> Result<WebSocketStream, Error> {
        validate(&self.security, url.as_str()).map_err(|_| Error::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied)))?;
        let connector = self.security.tls.as_ref().map(crate::http_tls::rustls_client).transpose()
            .map_err(|_| Error::Io(std::io::Error::from(std::io::ErrorKind::InvalidData)))?
            .map(|config| Connector::Rustls(Arc::new(config)));
        let mut request = url.as_str().into_client_request()?;
        for (name, value) in headers { request.headers_mut().insert(name, value); }
        let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(4 * 1024 * 1024)).max_frame_size(Some(4 * 1024 * 1024));
        tokio::select! {
            biased;
            _ = self.security.credentials_invalidated() => Err(Error::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied))),
            result = tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::connect_async_tls_with_config(request, Some(config), false, connector)) => {
                result.map_err(|_| Error::Io(std::io::Error::from(std::io::ErrorKind::TimedOut)))?
                    .map(|(socket, _)| WebSocketStream(socket))
            }
        }
    }
}

pub(super) fn classify(error: &Error) -> (&'static str, bool) {
    match error {
        Error::Http(response) if response.status().is_server_error() || response.status().as_u16() == 429 => ("Socket.IO server unavailable; reconnecting", true),
        Error::Http(_) => ("Socket.IO handshake rejected; check authentication and endpoint", false),
        Error::Tls(_) => ("Socket.IO TLS validation failed; check certificates", false),
        Error::Io(e) if matches!(e.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput | std::io::ErrorKind::PermissionDenied) => ("Socket.IO transport validation failed; check security settings", false),
        Error::Io(_) | Error::ConnectionClosed | Error::AlreadyClosed => ("Socket.IO connection interrupted; reconnecting", true),
        _ => ("Socket.IO protocol configuration rejected; check settings and reconnect", false),
    }
}
