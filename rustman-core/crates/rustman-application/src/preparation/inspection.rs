use super::*;

/// Deliberately excludes resolved path, query/header values and body bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequestContext {
    pub origin: String,
    pub method: String,
    pub header_names: Vec<String>,
    pub query_names: Vec<String>,
    pub authorization: String,
    pub follow_redirects: bool,
    pub cookies_enabled: bool,
    pub proxy_enabled: bool,
    pub tls_profile_selected: bool,
    pub insecure_tls: bool,
    pub timeout_ms: u32,
}

/// Preview before scripts; no transport, script, file read or persistence side effects.
pub fn inspect_http_context(
    definition: &RequestDefinition,
    environment: TemplateContext,
    options: &PreparationOptions,
) -> Result<HttpRequestContext, PreparationError> {
    let ProtocolDefinition::Http(input) = &definition.protocol else {
        return Err(PreparationError::UnsupportedProtocol("non-HTTP"));
    };
    let mut input = input.clone();
    input.scripts = Scripts::default();
    input.body = HttpBody::None;
    let prepared = prepare_http(&input, &request_context(definition, environment), options)?;
    let ProtocolOperation::HttpRequest {
        method,
        url,
        headers,
        ..
    } = prepared.operation
    else {
        unreachable!()
    };
    rustman_protocol_api::endpoint::validate_http_endpoint(&url).map_err(|_| {
        PreparationError::InvalidUrl("Expected a valid HTTP or HTTPS endpoint".into())
    })?;
    let url = Url::parse(&url)
        .map_err(|_| PreparationError::InvalidUrl("Invalid HTTP endpoint".into()))?;
    let ProtocolConfig::Http(config) = prepared.config else {
        unreachable!()
    };
    Ok(HttpRequestContext {
        origin: url.origin().ascii_serialization(),
        method: format!("{method:?}").to_uppercase(),
        header_names: headers.into_iter().map(|(name, _)| name).collect(),
        query_names: url
            .query_pairs()
            .map(|(name, _)| name.into_owned())
            .collect(),
        authorization: match input.auth {
            Authorization::None => "None",
            Authorization::Basic { .. } => "Basic",
            Authorization::Bearer { .. } => "Bearer",
            Authorization::ApiKey(_) => "Session API key",
            Authorization::OAuth(_) => "Session OAuth",
        }
        .into(),
        follow_redirects: config.follow_redirects,
        cookies_enabled: config.store_received_cookies,
        proxy_enabled: input.policy.use_workspace_proxy,
        tls_profile_selected: input.tls_profile.is_some(),
        insecure_tls: config.accept_invalid_certificates || config.accept_invalid_hostnames,
        timeout_ms: config.timeout_ms,
    })
}
