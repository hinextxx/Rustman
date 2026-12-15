//! Captures stream request input without retaining GUI state or secrets in diagnostics.
use crate::environment::TemplateContext;
use base64::{Engine, engine::general_purpose::STANDARD};
use rustman_domain::request::{HeaderAuthKind, InputRow, SseDefinition};
use rustman_protocol_api::{ProtocolError, SseConnectionConfig};

pub fn prepare_sse_connection(
    draft: &SseDefinition,
    variables: &[InputRow],
    context: &TemplateContext,
) -> Result<SseConnectionConfig, ProtocolError> {
    let context = context.clone().with_precedence(
        variables
            .iter()
            .filter(|row| row.enabled)
            .map(|row| (row.key.as_str(), row.value.as_str())),
    );
    if draft.options.auth.enabled && draft.options.auth.kind == HeaderAuthKind::ApiKey {
        return Err(ProtocolError::InvalidConfiguration(
            "SSE supports None, Basic and Bearer authorization; use headers for API keys".into(),
        ));
    }
    let headers = prepare_headers(&draft.options.headers, &draft.options.auth, &context)?;
    let resolve = |value: &str| {
        context
            .resolve(value)
            .map_err(|e| ProtocolError::InvalidConfiguration(e.to_string()))
    };
    Ok(SseConnectionConfig {
        security: Default::default(),
        url: resolve(draft.url.trim())?,
        event_type: resolve(draft.event_type.trim())?,
        headers,
    })
}

/// Resolve header templates and explicit basic/bearer/API-key authorization once.
pub fn prepare_headers(
    rows: &[InputRow],
    auth: &rustman_domain::request::HeaderAuthorization,
    context: &TemplateContext,
) -> Result<Vec<(String, String)>, ProtocolError> {
    let resolve = |value: &str| {
        context
            .resolve(value)
            .map_err(|error| ProtocolError::InvalidConfiguration(error.to_string()))
    };
    let mut headers = Vec::new();
    for row in rows
        .iter()
        .filter(|row| row.enabled && !row.key.trim().is_empty())
    {
        let key = resolve(&row.key)?;
        if auth.enabled
            && auth.kind != HeaderAuthKind::None
            && key.trim().eq_ignore_ascii_case("authorization")
        {
            continue;
        }
        headers.push((key, resolve(&row.value)?));
    }
    if auth.missing_required_credential() {
        return Err(ProtocolError::InvalidConfiguration(
            "Authorization requires an available credential".into(),
        ));
    }
    if auth.enabled {
        match auth.kind {
            HeaderAuthKind::None => {}
            HeaderAuthKind::Basic => {
                let user = resolve(&auth.username)?;
                let password = resolve(auth.password.value().unwrap())?;
                headers.push((
                    "Authorization".into(),
                    format!("Basic {}", STANDARD.encode(format!("{user}:{password}"))),
                ));
            }
            HeaderAuthKind::Bearer => headers.push((
                "Authorization".into(),
                format!("Bearer {}", resolve(auth.token.value().unwrap())?),
            )),
            HeaderAuthKind::ApiKey => {
                headers.push(("x-api-key".into(), resolve(auth.token.value().unwrap())?));
            }
        }
    }
    Ok(headers)
}
