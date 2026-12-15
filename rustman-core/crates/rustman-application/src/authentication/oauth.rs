use super::*;
use crate::preparation::{ArtifactReader, PreparationOptions};
use rustman_domain::{
    ExecutionId,
    authentication::{OAuthConfig, OAuthGrant},
};
use rustman_protocol_api::{
    HttpConnectionConfig,
    oauth::{OAuthOperation, OAuthTokenRequest, OAuthTokens, OAuthTransport},
};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuthStatus {
    Configured,
    Pending,
    Ready,
    Expired,
    Failed,
}

pub(super) struct OAuthEntry {
    pub(super) invalidation: CancellationToken,
    config: OAuthConfig,
    secret: Option<Zeroizing<String>>,
    generation: ExecutionId,
    status: OAuthStatus,
    tokens: Option<OAuthTokens>,
    resolved: Option<OAuthConfig>,
    deadline: Option<Instant>,
}
pub struct OAuthLease {
    operation: OAuthOperation,
    bound_config: Option<OAuthConfig>,
    config: OAuthConfig,
    generation: ExecutionId,
    secret: Option<Zeroizing<String>>,
}

impl AuthenticationSession {
    pub(super) fn oauth_guard(
        &self,
        config: &OAuthConfig,
    ) -> Result<rustman_protocol_api::HttpCredentialGuard, PreparationError> {
        let (generation, invalidation, deadline) = self
            .oauth
            .lock()
            .ok()
            .and_then(|entries| {
                entries
                    .get(&config.credential)
                    .filter(|e| e.config == *config && e.status == OAuthStatus::Ready)
                    .map(|e| (e.generation, e.invalidation.clone(), e.deadline))
            })
            .ok_or_else(|| PreparationError::Authentication("OAuth token unavailable".into()))?;
        let session = self.clone();
        let config = config.clone();
        Ok(rustman_protocol_api::HttpCredentialGuard::with_lifetime(move || {
            session.oauth.lock().is_ok_and(|entries| {
                entries.get(&config.credential).is_some_and(|e| {
                    e.config == config
                        && e.generation == generation
                        && e.status == OAuthStatus::Ready
                        && e.deadline.is_some_and(|deadline| Instant::now() < deadline)
                })
            })
        }, invalidation, deadline))
    }
    pub fn configure_oauth(&self, config: OAuthConfig, secret: String) -> Result<(), &'static str> {
        if config.client_id.trim().is_empty()
            || config.client_id.len() > 4096
            || config.token_url.len() > 4096
            || config.resource_origin.len() > 4096
            || config.scopes.len() > 4096
            || config.authorization_url.len() > 4096
            || (secret.is_empty() && config.grant == OAuthGrant::ClientCredentials)
            || secret.len() > MAX_SECRET_BYTES
        {
            return Err(
                "Enter OAuth endpoints, Client ID and a session-only Client Secret; fields are bounded",
            );
        }
        let mut entries = self
            .oauth
            .lock()
            .map_err(|_| "Authentication session unavailable")?;
        if entries.len() >= 32 && !entries.contains_key(&config.credential) {
            return Err("OAuth session limit reached; clear unused credentials first");
        }
        if let Some(previous) = entries.insert(
            config.credential,
            OAuthEntry {
                invalidation: CancellationToken::new(),
                config,
                secret: if secret.is_empty() {
                    None
                } else {
                    Some(Zeroizing::new(secret))
                },
                generation: ExecutionId::new(),
                status: OAuthStatus::Configured,
                tokens: None,
                resolved: None,
                deadline: None,
            },
        ) { previous.invalidation.cancel(); }
        Ok(())
    }
    pub fn oauth_statuses(&self) -> HashMap<CredentialId, OAuthStatus> {
        self.oauth
            .lock()
            .map(|entries| {
                entries
                    .iter()
                    .map(|(id, e)| (*id, e.status.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn refreshable_oauth(&self) -> std::collections::HashSet<CredentialId> {
        self.oauth
            .lock()
            .map(|entries| {
                entries
                    .iter()
                    .filter(|(_, e)| {
                        e.status != OAuthStatus::Pending
                            && e.tokens.as_ref().is_some_and(|t| t.refresh_token.is_some())
                    })
                    .map(|(id, _)| *id)
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn fail_pending_oauth(&self, id: CredentialId) {
        if let Ok(mut entries) = self.oauth.lock() {
            if let Some(entry) = entries.get_mut(&id) {
                if entry.status == OAuthStatus::Pending {
                    entry.status = OAuthStatus::Failed;
                }
            }
        }
    }
    pub fn expire_oauth(&self) -> bool {
        let Ok(mut entries) = self.oauth.lock() else {
            return false;
        };
        let mut changed = false;
        for entry in entries.values_mut() {
            if entry.status == OAuthStatus::Ready
                && entry.deadline.is_some_and(|end| Instant::now() >= end)
            {
                entry.status = OAuthStatus::Expired;
                changed = true;
            }
        }
        changed
    }
    pub fn begin_oauth(&self, config: &OAuthConfig) -> Result<OAuthLease, &'static str> {
        self.begin_operation(config, false)
    }
    pub fn begin_oauth_refresh(&self, config: &OAuthConfig) -> Result<OAuthLease, &'static str> {
        self.begin_operation(config, true)
    }
    fn begin_operation(
        &self,
        config: &OAuthConfig,
        refresh: bool,
    ) -> Result<OAuthLease, &'static str> {
        let mut entries = self
            .oauth
            .lock()
            .map_err(|_| "Authentication session unavailable")?;
        let entry = entries
            .get_mut(&config.credential)
            .filter(|entry| entry.config == *config)
            .ok_or("OAuth credentials unavailable; configure them for this session")?;
        if entry.status == OAuthStatus::Pending {
            return Err("OAuth acquisition is already pending");
        }
        let operation = if refresh {
            OAuthOperation::Refresh(
                entry
                    .tokens
                    .as_ref()
                    .and_then(|tokens| tokens.refresh_token.clone())
                    .ok_or("No refresh token is available; authorize again")?,
            )
        } else {
            OAuthOperation::Acquire
        };
        let bound_config = if refresh {
            entry.resolved.clone()
        } else {
            None
        };
        entry.invalidation.cancel();
        entry.invalidation = CancellationToken::new();
        entry.generation = ExecutionId::new();
        entry.status = OAuthStatus::Pending;
        entry.tokens = None;
        entry.deadline = None;
        Ok(OAuthLease {
            operation,
            bound_config,
            config: config.clone(),
            generation: entry.generation,
            secret: entry.secret.clone(),
        })
    }
    pub async fn acquire_oauth(
        &self,
        lease: OAuthLease,
        context: TemplateContext,
        options: PreparationOptions,
        artifacts: &dyn ArtifactReader,
        transport: &dyn OAuthTransport,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        let work = async {
            let config = resolve_config(&lease.config, &context).map_err(str::to_string)?;
            if lease
                .bound_config
                .as_ref()
                .is_some_and(|bound| *bound != config)
            {
                return Err(
                    "OAuth configuration changed; authorize again instead of refreshing".into(),
                );
            }
            let proxy = if config.use_workspace_proxy {
                let scheme = url::Url::parse(&config.token_url).map_err(|_| "Invalid token URL")?;
                let proxy = if scheme.scheme() == "https" {
                    &options.https_proxy
                } else {
                    &options.http_proxy
                };
                Some(proxy.clone().filter(|p| !p.trim().is_empty()).ok_or(
                    "Configure a proxy for the token endpoint, or disable its proxy option",
                )?)
            } else {
                None
            };
            let tls = match &config.token_tls_profile {
                Some(selection) => Some(
                    crate::tls::prepare_tls(selection, &config.token_url, &options, artifacts)
                        .await
                        .map_err(|e| e.to_string())?,
                ),
                None => None,
            };
            let https = config.token_url.starts_with("https:");
            let connection = HttpConnectionConfig {
                tls,
                follow_redirects: false,
                timeout_ms: 30000,
                store_received_cookies: false,
                http_proxy: if https { None } else { proxy.clone() },
                https_proxy: if https { proxy } else { None },
                accept_invalid_certificates: false,
                accept_invalid_hostnames: false,
                max_response_bytes: 128 * 1024,
            };
            let secret = lease
                .secret
                .as_ref()
                .map(|secret| context.resolve(secret).map(Zeroizing::new))
                .transpose()
                .map_err(|_| "Could not resolve Client Secret template")?;
            if secret
                .as_ref()
                .is_some_and(|value| value.is_empty() || value.len() > MAX_SECRET_BYTES)
            {
                return Err("Resolved Client Secret is empty or exceeds 16384 bytes".into());
            }
            let tokens = transport
                .exchange(
                    OAuthTokenRequest {
                        operation: lease.operation.clone(),
                        config: config.clone(),
                        client_secret: secret,
                        connection,
                    },
                    cancel.clone(),
                )
                .await
                .map_err(|e| e.to_string())?;
            Ok::<_, String>((config, tokens))
        };
        let deadline = if lease.config.grant == OAuthGrant::AuthorizationCodePkce
            && matches!(lease.operation, OAuthOperation::Acquire)
        {
            120
        } else {
            30
        };
        let result = tokio::select! {
            biased;
            ()=cancel.cancelled()=>Err("OAuth authorization canceled".into()),
            result=tokio::time::timeout(Duration::from_secs(deadline),work)=>result.unwrap_or_else(|_|Err("OAuth authorization timed out".into())),
        };
        let mut entries = self
            .oauth
            .lock()
            .map_err(|_| "Authentication session unavailable")?;
        let entry = entries
            .get_mut(&lease.config.credential)
            .filter(|e| e.generation == lease.generation && e.config == lease.config)
            .ok_or("OAuth configuration changed or was cleared; result discarded")?;
        match result {
            Ok((resolved, mut tokens)) if !cancel.is_cancelled() => {
                if tokens.refresh_token.is_none() {
                    if let OAuthOperation::Refresh(previous) = &lease.operation {
                        tokens.refresh_token = Some(previous.clone());
                    }
                }
                let ttl = tokens
                    .expires_in
                    .unwrap_or(Duration::from_secs(3600))
                    .min(Duration::from_secs(86400));
                entry.status = if ttl.is_zero() {
                    OAuthStatus::Expired
                } else {
                    OAuthStatus::Ready
                };
                entry.deadline = Some(Instant::now() + ttl);
                entry.resolved = Some(resolved);
                entry.tokens = Some(tokens);
                Ok(())
            }
            Ok(_) => {
                entry.status = OAuthStatus::Failed;
                Err("OAuth authorization canceled".into())
            }
            Err(error) => {
                entry.status = OAuthStatus::Failed;
                Err(error)
            }
        }
    }
    pub fn apply_oauth(
        &self,
        config: &OAuthConfig,
        context: &TemplateContext,
        url: &url::Url,
        headers: &mut Vec<(String, String)>,
    ) -> Result<(), PreparationError> {
        let resolved = resolve_config(config, context)
            .map_err(|e| PreparationError::Authentication(e.into()))?;
        if url.origin().ascii_serialization() != resolved.resource_origin {
            return Err(PreparationError::Authentication(
                "Request URL does not match the OAuth resource origin".into(),
            ));
        }
        let entries = self.oauth.lock().map_err(|_| {
            PreparationError::Authentication("Authentication session unavailable".into())
        })?;
        let entry = entries
            .get(&config.credential)
            .filter(|e| e.config == *config && e.resolved.as_ref() == Some(&resolved))
            .ok_or_else(|| {
                PreparationError::Authentication(
                    "OAuth token unavailable for this configuration; get a token first".into(),
                )
            })?;
        if entry.status != OAuthStatus::Ready
            || entry.deadline.is_none_or(|end| Instant::now() >= end)
        {
            return Err(PreparationError::Authentication(
                "OAuth token missing, expired or pending; acquire or refresh it before Send".into(),
            ));
        }
        let token = entry
            .tokens
            .as_ref()
            .ok_or_else(|| PreparationError::Authentication("OAuth token unavailable".into()))?;
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
        headers.push((
            "Authorization".into(),
            format!("Bearer {}", token.access_token.as_str()),
        ));
        Ok(())
    }
}

fn resolve_config(
    config: &OAuthConfig,
    context: &TemplateContext,
) -> Result<OAuthConfig, &'static str> {
    let mut resolved = config.clone();
    for field in [
        &mut resolved.client_id,
        &mut resolved.token_url,
        &mut resolved.scopes,
        &mut resolved.resource_origin,
    ] {
        *field = context
            .resolve(field)
            .map_err(|_| "Could not resolve OAuth configuration templates")?;
        if field.len() > 4096 {
            return Err("Resolved OAuth field exceeds 4096 bytes");
        }
    }
    if resolved.client_id.trim().is_empty() {
        return Err("Client ID is required");
    }
    validate_url(&resolved.token_url)?;
    if resolved.grant == OAuthGrant::AuthorizationCodePkce {
        resolved.authorization_url = context
            .resolve(&resolved.authorization_url)
            .map_err(|_| "Could not resolve authorization endpoint")?;
        if resolved.authorization_url.len() > 4096 {
            return Err("Resolved authorization endpoint exceeds 4096 bytes");
        }
        validate_url(&resolved.authorization_url)?;
    } else {
        resolved.authorization_url.clear();
    }
    let origin = validate_url(&resolved.resource_origin)?;
    if origin.origin().ascii_serialization() != resolved.resource_origin {
        return Err("Resource scope must be an exact HTTP(S) origin without a path");
    }
    Ok(resolved)
}

fn validate_url(value: &str) -> Result<url::Url, &'static str> {
    let url = url::Url::parse(value).map_err(|_| "Invalid OAuth endpoint")?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
        || (url.scheme() != "https"
            && !(url.scheme() == "http"
                && (matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
                    || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback()))))
    {
        return Err(
            "OAuth endpoints require HTTPS, except explicit loopback HTTP; embedded credentials and fragments are forbidden",
        );
    }
    Ok(url)
}
