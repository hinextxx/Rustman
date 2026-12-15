//! Shared application policy. Adapters receive resolved material, never saved profiles.
use crate::{
    environment::TemplateContext,
    preparation::{ArtifactReader, PreparationError, PreparationOptions},
};
use rustman_domain::authentication::{HttpSecurity, SessionAuthorization};
use rustman_protocol_api::HttpSecurityConfig;

#[derive(Clone)]
pub struct PreparedHttpSecurity {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub transport: HttpSecurityConfig,
}

pub async fn prepare_websocket(
    settings: &HttpSecurity,
    url: &str,
    headers: Vec<(String, String)>,
    context: &TemplateContext,
    options: &PreparationOptions,
    artifacts: &dyn ArtifactReader,
) -> Result<PreparedHttpSecurity, PreparationError> {
    if settings.use_workspace_proxy {
        return Err(PreparationError::Authentication("WebSocket proxies are not supported; choose direct transport".into()));
    }
    let endpoint = rustman_protocol_api::websocket_http_endpoint(url)
        .map_err(|e| PreparationError::InvalidUrl(e.into()))?;
    let mut prepared = prepare(settings, &endpoint, headers, context, options, artifacts).await?;
    let mut endpoint = url::Url::parse(&prepared.url).map_err(|_| PreparationError::InvalidUrl("Invalid prepared handshake".into()))?;
    let scheme = if endpoint.scheme() == "https" { "wss" } else { "ws" };
    endpoint.set_scheme(scheme).map_err(|_| PreparationError::InvalidUrl("Invalid prepared handshake scheme".into()))?;
    prepared.url = endpoint.into();
    Ok(prepared)
}

pub fn subscription_init(input: &str, context: &TemplateContext) -> Result<Option<serde_json::Value>, PreparationError> {
    if input.trim().is_empty() { return Ok(None); }
    if input.len() > 16384 { return Err(PreparationError::Authentication("Connection init exceeds 16384 bytes".into())); }
    let resolved = context.resolve(input)?;
    if resolved.len() > 16384 { return Err(PreparationError::Authentication("Resolved connection init exceeds 16384 bytes".into())); }
    let value: serde_json::Value = serde_json::from_str(&resolved)
        .map_err(|_| PreparationError::Authentication("Connection init must be a JSON object".into()))?;
    if !value.is_object() { return Err(PreparationError::Authentication("Connection init must be a JSON object".into())); }
    Ok(Some(value))
}
impl std::fmt::Debug for PreparedHttpSecurity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedHttpSecurity")
            .finish_non_exhaustive()
    }
}

pub async fn prepare(
    settings: &HttpSecurity,
    url: &str,
    mut headers: Vec<(String, String)>,
    context: &TemplateContext,
    options: &PreparationOptions,
    artifacts: &dyn ArtifactReader,
) -> Result<PreparedHttpSecurity, PreparationError> {
    let mut url = url::Url::parse(url)
        .map_err(|_| PreparationError::InvalidUrl("Invalid HTTP endpoint".into()))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(PreparationError::InvalidUrl(
            "HTTP security requires an HTTP(S) endpoint without embedded credentials or fragment"
                .into(),
        ));
    }
    let mut transport = HttpSecurityConfig::default();
    if settings.use_workspace_proxy {
        let proxy = if url.scheme() == "https" {
            &options.https_proxy
        } else {
            &options.http_proxy
        };
        let proxy = proxy
            .as_ref()
            .filter(|value| !value.trim().is_empty())
            .ok_or(PreparationError::ProxyUnavailable)?;
        if url.scheme() == "https" {
            transport.https_proxy = Some(proxy.clone());
        } else {
            transport.http_proxy = Some(proxy.clone());
        }
    }
    if let Some(selection) = &settings.tls_profile {
        transport.tls =
            Some(crate::tls::prepare_tls(selection, url.as_str(), options, artifacts).await?);
    }
    if let Some(auth) = &settings.authentication {
        // Capture validity before injection: concurrent replacement can only invalidate this lease.
        transport.credential_guard = Some(options.authentication.credential_guard(auth)?);
        match auth {
            SessionAuthorization::ApiKey(config) => {
                options
                    .authentication
                    .apply_api_key(config, context, &mut url, &mut headers)?
            }
            SessionAuthorization::OAuth(config) => {
                options
                    .authentication
                    .apply_oauth(config, context, &url, &mut headers)?
            }
        }
        transport.session_auth = true;
        transport.validate_credentials().map_err(|_| {
            PreparationError::Authentication(
                "Session credentials changed during preparation".into(),
            )
        })?;
    }
    Ok(PreparedHttpSecurity {
        url: url.into(),
        headers,
        transport,
    })
}
