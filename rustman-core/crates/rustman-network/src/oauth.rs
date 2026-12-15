//! oauth2 owns protocol encoding/decoding; reqwest/rustls owns bounded HTTP I/O.
use oauth2::{
    AuthType, ClientId, ClientSecret, Scope, TokenResponse, TokenUrl,
    basic::{BasicClient, BasicTokenType},
};
use rustman_protocol_api::oauth::*;
use std::{io, time::Duration};

#[derive(Default)]
pub struct OAuthClient {
    pub browser: Option<std::sync::Arc<dyn OAuthBrowser>>,
}

#[async_trait::async_trait]
impl OAuthTransport for OAuthClient {
    async fn exchange(
        &self,
        request: OAuthTokenRequest,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<OAuthTokens, OAuthError> {
        tokio::select! {
            biased;
            ()=cancel.cancelled()=>Err(OAuthError::Cancelled),
            result=tokio::time::timeout(Duration::from_secs(120),exchange(request,self.browser.as_deref()))=> result.map_err(|_|OAuthError::TimedOut)?,
        }
    }
}

async fn exchange(
    request: OAuthTokenRequest,
    browser: Option<&dyn OAuthBrowser>,
) -> Result<OAuthTokens, OAuthError> {
    crate::install_tls_provider();
    let config = request.connection;
    if config.accept_invalid_certificates || config.accept_invalid_hostnames {
        return Err(OAuthError::InvalidConfiguration);
    }
    let url = validate_endpoint(&request.config.token_url)?;
    let transport = rustman_protocol_api::HttpSecurityConfig {
        tls: config.tls,
        http_proxy: config.http_proxy,
        https_proxy: config.https_proxy,
        ..Default::default()
    };
    let builder = crate::http_security::client_builder(&transport, url.as_str())
        .map_err(|_| OAuthError::InvalidConfiguration)?
        .timeout(Duration::from_secs(30));
    let http = builder.build().map_err(|_| OAuthError::Transport)?;
    let client = BasicClient::new(ClientId::new(request.config.client_id.clone()))
        .set_token_uri(
            TokenUrl::new(request.config.token_url.clone())
                .map_err(|_| OAuthError::InvalidConfiguration)?,
        )
        .set_auth_type(match request.config.client_authentication {
            OAuthClientAuthentication::Basic => AuthType::BasicAuth,
            OAuthClientAuthentication::Body => AuthType::RequestBody,
        });
    let client = if let Some(secret) = request.client_secret {
        client.set_client_secret(ClientSecret::new(secret.to_string()))
    } else {
        client
    };
    let http = move |request: oauth2::HttpRequest| {
        let http = http.clone();
        async move {
            let request: reqwest::Request = request
                .try_into()
                .map_err(|_| io::Error::other("Invalid token request"))?;
            let mut response = http
                .execute(request)
                .await
                .map_err(|_| io::Error::other("Token connection failed"))?;
            if response.content_length().is_some_and(|n| n > 128 * 1024) {
                return Err(io::Error::other("Token response too large"));
            }
            let mut result = oauth2::http::Response::builder().status(response.status());
            for (name, value) in response.headers() {
                result = result.header(name, value);
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| io::Error::other("Token response failed"))?
            {
                if bytes.len() + chunk.len() > 128 * 1024 {
                    return Err(io::Error::other("Token response too large"));
                }
                bytes.extend_from_slice(&chunk);
            }
            result
                .body(bytes)
                .map_err(|_| io::Error::other("Invalid token response"))
        }
    };
    let result = match request.operation {
        OAuthOperation::Refresh(value) => {
            let refresh = oauth2::RefreshToken::new(value.to_string());
            client
                .exchange_refresh_token(&refresh)
                .request_async(&http)
                .await
        }
        OAuthOperation::Acquire if request.config.grant == OAuthGrant::AuthorizationCodePkce => {
            let grant = pkce::authorize(
                &request.config,
                browser.ok_or(OAuthError::InvalidConfiguration)?,
            )
            .await?;
            client
                .set_redirect_uri(grant.redirect)
                .exchange_code(grant.code)
                .set_pkce_verifier(grant.verifier)
                .request_async(&http)
                .await
        }
        OAuthOperation::Acquire => {
            client
                .exchange_client_credentials()
                .add_scopes(
                    request
                        .config
                        .scopes
                        .split_whitespace()
                        .map(|s| Scope::new(s.into())),
                )
                .request_async(&http)
                .await
        }
    };
    let token = result.map_err(|error| match error {
        oauth2::RequestTokenError::ServerResponse(_) => OAuthError::Rejected,
        oauth2::RequestTokenError::Request(_) => OAuthError::Transport,
        _ => OAuthError::InvalidResponse,
    })?;
    if token.token_type() != &BasicTokenType::Bearer
        || token.access_token().secret().is_empty()
        || token.access_token().secret().len() > 16384
        || token
            .access_token()
            .secret()
            .bytes()
            .any(|c| c.is_ascii_control())
        || token
            .refresh_token()
            .is_some_and(|t| t.secret().len() > 16384)
    {
        return Err(OAuthError::InvalidResponse);
    }
    Ok(OAuthTokens {
        access_token: token.access_token().secret().clone().into(),
        refresh_token: token.refresh_token().map(|t| t.secret().clone().into()),
        expires_in: token.expires_in(),
    })
}

fn validate_endpoint(value: &str) -> Result<url::Url, OAuthError> {
    let url = url::Url::parse(value).map_err(|_| OAuthError::InvalidConfiguration)?;
    let loopback = matches!(url.host(),Some(url::Host::Ipv4(ip)) if ip.is_loopback())
        || matches!(url.host(),Some(url::Host::Ipv6(ip)) if ip.is_loopback());
    if !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.host().is_none()
        || (url.scheme() != "https" && !(url.scheme() == "http" && loopback))
    {
        return Err(OAuthError::InvalidConfiguration);
    }
    Ok(url)
}
mod pkce;
