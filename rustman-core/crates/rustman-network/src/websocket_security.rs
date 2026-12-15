//! Strict HTTP upgrade security. Framing, TLS and handshakes stay library-owned.
use async_tungstenite::{
    WebSocketStream,
    tokio::ConnectStream,
    tungstenite::{self, handshake::client::Request, protocol::WebSocketConfig},
};
use rustman_protocol_api::{HttpSecurityConfig, ProtocolError};
use std::{sync::Arc, time::Duration};

fn invalid(message: &str) -> ProtocolError {
    ProtocolError::InvalidConfiguration(message.into())
}

pub(crate) fn validate(config: &HttpSecurityConfig, endpoint: &str) -> Result<(), ProtocolError> {
    config.validate_credentials()?;
    let endpoint = rustman_protocol_api::websocket_http_endpoint(endpoint).map_err(invalid)?;
    if config.http_proxy.is_some() || config.https_proxy.is_some() {
        return Err(invalid(
            "WebSocket proxies are not supported; choose direct transport",
        ));
    }
    if let Some(tls) = &config.tls {
        if !rustman_protocol_api::matches_tls_origin(&tls.origin, &endpoint) {
            return Err(invalid(
                "WebSocket TLS profile does not match the handshake HTTPS origin",
            ));
        }
        crate::http_tls::validate_http_tls(tls)?;
    }
    Ok(())
}

fn connector(
    config: &HttpSecurityConfig,
) -> Result<Option<tokio_rustls::TlsConnector>, ProtocolError> {
    let Some(tls) = &config.tls else {
        return Ok(None);
    };
    Ok(Some(tokio_rustls::TlsConnector::from(Arc::new(crate::http_tls::rustls_client(tls)?))))
}

pub(crate) async fn connect(
    request: Request,
    security: &HttpSecurityConfig,
    timeout: Duration,
    max_bytes: usize,
) -> Result<WebSocketStream<ConnectStream>, ProtocolError> {
    crate::install_tls_provider();
    validate(security, &request.uri().to_string())?;
    let connector = connector(security)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(max_bytes))
        .max_frame_size(Some(max_bytes));
    tokio::select! {
        biased;
        _ = security.credentials_invalidated() => Err(invalid("Session credentials expired, changed or cleared; authorize and reconnect")),
        result = tokio::time::timeout(timeout, async_tungstenite::tokio::connect_async_with_tls_connector_and_config(request, connector, Some(config))) => {
            result.map_err(|_| ProtocolError::Transport("WebSocket handshake timed out".into()))?
                .map(|(socket, _)| socket)
                .map_err(|error| ProtocolError::Transport(error_message(error)))
        }
    }
}

pub(crate) fn error_message(error: tungstenite::Error) -> String {
    match error {
        tungstenite::Error::Http(response) => format!(
            "WebSocket handshake returned HTTP {}",
            response.status().as_u16()
        ),
        tungstenite::Error::Tls(_) => "WebSocket TLS validation failed".into(),
        tungstenite::Error::Io(_) => {
            "WebSocket transport failed; check the endpoint and TLS configuration".into()
        }
        _ => "WebSocket protocol or handshake failed".into(),
    }
}
