//! Strict HTTP-derived transports share trust/proxy policy, not WebSocket settings.
use rustman_protocol_api::{HttpSecurityConfig, ProtocolError};

pub(crate) fn client_builder(
    config: &HttpSecurityConfig,
    url: &str,
) -> Result<reqwest::ClientBuilder, ProtocolError> {
    crate::install_tls_provider();
    config.validate_credentials()?;
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none());
    if let Some(tls) = &config.tls {
        if !rustman_protocol_api::matches_tls_origin(&tls.origin, url)
            || (tls.client_key_pem.is_some()
                && (config.http_proxy.is_some() || config.https_proxy.is_some()))
        {
            return Err(ProtocolError::InvalidConfiguration(
                "TLS origin mismatch or unsupported mTLS with proxy".into(),
            ));
        }
        builder = crate::http_tls::configure(builder, tls)?;
    }
    if let Some(proxy) = &config.http_proxy {
        builder = builder.proxy(
            reqwest::Proxy::http(proxy)
                .map_err(|_| ProtocolError::InvalidConfiguration("Invalid HTTP proxy".into()))?,
        );
    }
    if let Some(proxy) = &config.https_proxy {
        builder = builder.proxy(
            reqwest::Proxy::https(proxy)
                .map_err(|_| ProtocolError::InvalidConfiguration("Invalid HTTPS proxy".into()))?,
        );
    }
    Ok(builder)
}
