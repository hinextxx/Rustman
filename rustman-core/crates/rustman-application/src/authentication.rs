mod oauth;
pub use oauth::{OAuthLease, OAuthStatus};
// Bounded application-session credentials, independent of GUI and persistence.
use crate::{environment::TemplateContext, preparation::PreparationError};
use rustman_domain::{
    CredentialId,
    authentication::{ApiKeyAuth, ApiKeyPlacement},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;
use tokio_util::sync::CancellationToken;

const MAX_SESSIONS: usize = 128;
const MAX_SECRET_BYTES: usize = 16 * 1024;

#[derive(Clone)]
struct ApiKeyEntry {
    invalidation: CancellationToken,
    generation: rustman_domain::ExecutionId,
    config: ApiKeyAuth,
    value: Zeroizing<String>,
}

#[derive(Clone, Default)]
pub struct AuthenticationSession {
    oauth: Arc<Mutex<HashMap<CredentialId, oauth::OAuthEntry>>>,
    api_keys: Arc<Mutex<HashMap<CredentialId, ApiKeyEntry>>>,
}

impl AuthenticationSession {
    /// Snapshot API keys for one run without replacing the interactive session.
    /// OAuth leases remain shared so explicit sign-out still cancels them.
    pub fn fork_for_run(&self) -> Result<Self, &'static str> {
        let mut keys = self.api_keys.lock().map_err(|_| "Authentication session unavailable")?.clone();
        for key in keys.values_mut() {
            key.invalidation = key.invalidation.child_token();
            key.generation = rustman_domain::ExecutionId::new();
        }
        Ok(Self { oauth: self.oauth.clone(), api_keys: Arc::new(Mutex::new(keys)) })
    }

    pub fn set_api_key(&self, config: ApiKeyAuth, value: String) -> Result<(), &'static str> {
        if config.key.is_empty()
            || config.key.len() > 1024
            || value.is_empty()
            || value.len() > MAX_SECRET_BYTES
        {
            return Err("Enter an API key name and a value of at most 16384 bytes");
        }
        let mut keys = self
            .api_keys
            .lock()
            .map_err(|_| "Authentication session unavailable")?;
        if keys.len() >= MAX_SESSIONS && !keys.contains_key(&config.credential) {
            return Err("Authentication session limit reached; clear unused credentials first");
        }
        if let Some(previous) = keys.insert(
            config.credential,
            ApiKeyEntry {
                invalidation: CancellationToken::new(),
                generation: rustman_domain::ExecutionId::new(),
                config,
                value: Zeroizing::new(value),
            },
        ) { previous.invalidation.cancel(); }
        Ok(())
    }

    pub fn available_credentials(&self) -> std::collections::HashSet<CredentialId> {
        self.api_keys
            .lock()
            .map(|keys| keys.keys().copied().collect())
            .unwrap_or_default()
    }

    pub fn clear_all(&self) {
        if let Ok(mut entries) = self.oauth.lock() {
            for entry in entries.values() { entry.invalidation.cancel(); }
            entries.clear();
        }
        if let Ok(mut keys) = self.api_keys.lock() {
            for entry in keys.values() { entry.invalidation.cancel(); }
            keys.clear();
        }
    }

    pub fn clear(&self, id: CredentialId) {
        if let Ok(mut entries) = self.oauth.lock() {
            if let Some(entry) = entries.remove(&id) { entry.invalidation.cancel(); }
        }
        if let Ok(mut keys) = self.api_keys.lock() {
            if let Some(entry) = keys.remove(&id) { entry.invalidation.cancel(); }
        }
    }

    pub fn api_key_available(&self, config: &ApiKeyAuth) -> bool {
        self.api_keys.lock().is_ok_and(|keys| {
            keys.get(&config.credential)
                .is_some_and(|entry| entry.config == *config)
        })
    }

    pub fn credential_guard(
        &self,
        auth: &rustman_domain::authentication::SessionAuthorization,
    ) -> Result<rustman_protocol_api::HttpCredentialGuard, PreparationError> {
        use rustman_domain::authentication::SessionAuthorization;
        match auth {
            SessionAuthorization::OAuth(config) => self.oauth_guard(config),
            SessionAuthorization::ApiKey(config) => {
                let (generation, invalidation) = self
                    .api_keys
                    .lock()
                    .ok()
                    .and_then(|keys| {
                        keys.get(&config.credential)
                            .filter(|e| e.config == *config)
                            .map(|e| (e.generation, e.invalidation.clone()))
                    })
                    .ok_or_else(|| {
                        PreparationError::Authentication("API key unavailable".into())
                    })?;
                let session = self.clone();
                let config = config.clone();
                Ok(rustman_protocol_api::HttpCredentialGuard::with_lifetime(move || {
                    session.api_keys.lock().is_ok_and(|keys| {
                        keys.get(&config.credential).is_some_and(|entry| {
                            entry.generation == generation && entry.config == config
                        })
                    })
                }, invalidation, None))
            }
        }
    }

    pub fn apply_api_key(
        &self,
        config: &ApiKeyAuth,
        context: &TemplateContext,
        url: &mut url::Url,
        headers: &mut Vec<(String, String)>,
    ) -> Result<(), PreparationError> {
        let entry = self
            .api_keys
            .lock()
            .ok()
            .and_then(|keys| keys.get(&config.credential).cloned())
            .filter(|entry| entry.config == *config)
            .ok_or_else(|| {
                PreparationError::Authentication(
                    "API key unavailable in this session; configure it again".into(),
                )
            })?;
        let key = context.resolve(&config.key)?;
        let value = context.resolve(&entry.value)?;
        if key.is_empty() || key.len() > 1024 || value.is_empty() || value.len() > MAX_SECRET_BYTES
        {
            return Err(PreparationError::Authentication(
                "Resolved API key name or value is invalid".into(),
            ));
        }
        match config.placement {
            ApiKeyPlacement::Header => {
                if key
                    .bytes()
                    .any(|c| !c.is_ascii_alphanumeric() && !b"!#$%&'*+-.^_`|~".contains(&c))
                    || value.bytes().any(|c| c == b'\r' || c == b'\n' || c == 0)
                {
                    return Err(PreparationError::Authentication(
                        "API key header contains invalid characters".into(),
                    ));
                }
                headers.retain(|(name, _)| !name.eq_ignore_ascii_case(&key));
                headers.push((key, value));
            }
            ApiKeyPlacement::Query => {
                let pairs: Vec<_> = url
                    .query_pairs()
                    .filter(|(name, _)| name != &key)
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                url.set_query(None);
                url.query_pairs_mut()
                    .extend_pairs(pairs)
                    .append_pair(&key, &value);
            }
        }
        Ok(())
    }
}
