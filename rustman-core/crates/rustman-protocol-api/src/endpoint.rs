use url::Url;

use crate::ProtocolError;

pub fn parse_network_endpoint(
    protocol: &str,
    value: &str,
    allowed_schemes: &[&str],
) -> Result<Url, ProtocolError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(ProtocolError::InvalidConfiguration(format!(
            "{protocol} URL cannot be empty"
        )));
    }

    let url = Url::parse(value).map_err(|error| {
        ProtocolError::InvalidConfiguration(format!("Invalid {protocol} URL: {error}"))
    })?;
    if !allowed_schemes.contains(&url.scheme()) {
        return Err(ProtocolError::InvalidConfiguration(format!(
            "{protocol} URL must use {}",
            readable_scheme_list(allowed_schemes)
        )));
    }
    if url.host_str().is_none() {
        return Err(ProtocolError::InvalidConfiguration(format!(
            "{protocol} URL must include a host"
        )));
    }
    Ok(url)
}

pub fn validate_websocket_endpoint(value: &str) -> Result<(), ProtocolError> {
    parse_network_endpoint("WebSocket", value, &["ws", "wss"]).map(|_| ())
}

pub fn validate_http_endpoint(value: &str) -> Result<(), ProtocolError> {
    parse_network_endpoint("REST", value, &["http", "https"]).map(|_| ())
}

pub fn endpoint_contains_template(value: &str) -> bool {
    (value.contains("{{") && value.contains("}}")) || (value.contains("<<") && value.contains(">>"))
}

fn readable_scheme_list(schemes: &[&str]) -> String {
    match schemes {
        [] => String::new(),
        [scheme] => (*scheme).to_string(),
        [first, second] => format!("{first} or {second}"),
        schemes => {
            let (last, leading) = schemes.split_last().expect("non-empty scheme list");
            format!("{}, or {last}", leading.join(", "))
        }
    }
}
