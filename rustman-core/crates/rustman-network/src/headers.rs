use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use rustman_protocol_api::ProtocolError;

pub(crate) fn header_map(headers: &[(String, String)]) -> Result<HeaderMap, ProtocolError> {
    let mut output = HeaderMap::new();
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.trim().as_bytes())
            .map_err(|_| ProtocolError::InvalidConfiguration("Invalid HTTP header name".into()))?;
        let mut value = HeaderValue::from_str(value)
            .map_err(|_| ProtocolError::InvalidConfiguration("Invalid HTTP header value".into()))?;
        if name == "authorization" || name == "proxy-authorization" || name == "cookie" {
            value.set_sensitive(true);
        }
        output.append(name, value);
    }
    Ok(output)
}
