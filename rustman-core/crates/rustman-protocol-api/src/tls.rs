//! Captured transport material, not a persistent certificate profile.
use serde::{Deserialize, Serialize};

pub const MAX_TLS_FILE_BYTES: u64 = 256 * 1024;

/// Raw MQTT TLS and HTTPS upgrades are separate certificate authorities/scopes.
/// WSS shares its HTTPS handshake scope, not the raw MQTT listener's scope.
pub fn tls_profile_origin(value: &str) -> Result<String, &'static str> {
    if value.starts_with("https:") { return https_origin(value); }
    if value.starts_with("tcps:") { return tcp_tls_origin(value); }
    if value.starts_with("tls:") { return nats_tls_origin(value); }
    if value.starts_with("rediss:") { return redis_tls_origin(value); }
    let url = url::Url::parse(value).map_err(|_| "Invalid TLS scope")?;
    if url.scheme() != "mqtts" || !matches!(url.path(), "" | "/")
        || url.query().is_some() || url.fragment().is_some()
        || !url.username().is_empty() || url.password().is_some()
        || value.chars().any(char::is_control)
    { return Err("TLS scope requires an HTTPS or MQTTS host and port without credentials or a path"); }
    mqtt_origin(&url)
}

/// Raw TCP TLS has no implicit port and never shares an HTTP/MQTT scope.
pub fn tcp_tls_origin(value: &str) -> Result<String, &'static str> {
    let url = url::Url::parse(value).map_err(|_| "Invalid TCP TLS endpoint")?;
    if url.scheme() != "tcps" || !url.path().is_empty() || url.query().is_some()
        || url.fragment().is_some() || !url.username().is_empty() || url.password().is_some()
        || value.trim() != value || value.chars().any(char::is_control)
    { return Err("TCP TLS requires tcps://host:port without credentials or a path"); }
    let host = url.host().ok_or("TCP TLS requires a host")?;
    let port = url.port().filter(|port| *port != 0).ok_or("TCP TLS requires an explicit nonzero port")?;
    Ok(format!("tcps://{host}:{port}"))
}

fn mqtt_origin(url: &url::Url) -> Result<String, &'static str> {
    let host = url.host().ok_or("TLS scope requires a host")?.to_string().to_ascii_lowercase();
    let port = url.port().unwrap_or(8883);
    if port == 0 { return Err("TLS scope requires a nonzero port"); }
    Ok(format!("mqtts://{host}{}", if port == 8883 { String::new() } else { format!(":{port}") }))
}

/// NATS TLS is an explicit independent origin, never HTTPS, raw TCP or plaintext NATS.
pub fn nats_tls_origin(value: &str) -> Result<String, &'static str> {
    let url = url::Url::parse(value).map_err(|_| "Invalid NATS TLS endpoint")?;
    if url.scheme() != "tls" || !matches!(url.path(), "" | "/")
        || url.query().is_some() || url.fragment().is_some()
        || !url.username().is_empty() || url.password().is_some()
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    { return Err("NATS TLS requires tls://IP:port without inline credentials or a path"); }
    let host = url.host().ok_or("NATS TLS requires an IP address")?;
    if url.host_str().unwrap_or("").trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_err() {
        return Err("NATS TLS DNS is not enabled");
    }
    let port = url.port().filter(|port| *port != 0).ok_or("NATS TLS requires an explicit nonzero port")?;
    Ok(format!("tls://{host}:{port}"))
}

/// Redis databases share one server identity. Other transport scopes are never valid here.
pub fn redis_tls_origin(value: &str) -> Result<String, &'static str> {
    crate::redis::tls_origin(value)
}

pub fn matches_tls_scope(scope: &str, endpoint: &str) -> bool {
    let Ok(url) = url::Url::parse(endpoint) else { return false; };
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() { return false; }
    match url.scheme() {
        "tls" => nats_tls_origin(endpoint).is_ok_and(|origin| origin == scope),
        "rediss" => redis_tls_origin(endpoint).is_ok_and(|origin| origin == scope),
        "tcps" => tcp_tls_origin(endpoint).is_ok_and(|origin| origin == scope),
        "https" => matches_tls_origin(scope, endpoint),
        "wss" => websocket_http_endpoint(endpoint).is_ok_and(|endpoint| matches_tls_origin(scope, &endpoint)),
        "mqtts" | "ssl" => mqtt_origin(&url).is_ok_and(|origin| origin == scope),
        _ => false,
    }
}

/// A WebSocket handshake uses the corresponding HTTP origin, never a different
/// host, port or security level. Saved TLS/OAuth scopes stay canonical HTTP(S).
pub fn websocket_http_endpoint(endpoint: &str) -> Result<String, &'static str> {
    let mut url = url::Url::parse(endpoint).map_err(|_| "Invalid WebSocket endpoint")?;
    let scheme = match url.scheme() {
        "ws" => "http",
        "wss" => "https",
        _ => return Err("WebSocket security requires ws:// or wss://"),
    };
    if url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("WebSocket endpoint cannot contain credentials or a fragment");
    }
    url.set_scheme(scheme).map_err(|_| "Invalid WebSocket scheme")?;
    Ok(url.into())
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsClientConfig {
    pub origin: String,
    pub ca_pem: Option<Vec<u8>>,
    pub client_certificate_pem: Option<Vec<u8>>,
    pub client_key_pem: Option<zeroize::Zeroizing<Vec<u8>>>,
}
impl std::fmt::Debug for TlsClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsClientConfig").finish_non_exhaustive()
    }
}
/// Credentials, paths, queries and fragments must never participate in a TLS scope.
pub fn https_origin(value: &str) -> Result<String, &'static str> {
    let url = url::Url::parse(value).map_err(|_| "TLS profiles require a valid HTTPS origin")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
        || value.chars().any(char::is_control)
    {
        return Err("TLS profiles require an HTTPS host and port without credentials or a path");
    }
    Ok(url.origin().ascii_serialization())
}
pub fn matches_tls_origin(origin: &str, endpoint: &str) -> bool {
    url::Url::parse(endpoint)
        .is_ok_and(|url| url.scheme() == "https" && url.origin().ascii_serialization() == origin)
}
