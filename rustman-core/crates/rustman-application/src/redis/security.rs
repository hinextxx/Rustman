//! Redis TLS preparation and bounded, revocable session credentials.
use crate::{
    environment::TemplateContext,
    preparation::{ArtifactReader, PreparationOptions},
};
use rustman_domain::{
    request::{RedisCredentialRef, RedisDefinition},
    CredentialId,
};
use rustman_protocol_api::{
    redis::{validate_endpoint, RedisAuthentication, RedisConfig, RedisSecurity},
    redis_tls_origin,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};
use tokio_util::sync::CancellationToken;

const MAX_CREDENTIALS: usize = 128;

struct Entry {
    reference: RedisCredentialRef,
    value: RedisAuthentication,
    authorization: CancellationToken,
}

impl Drop for Entry {
    fn drop(&mut self) {
        self.authorization.cancel();
    }
}

#[derive(Default)]
struct Store {
    entries: Mutex<HashMap<CredentialId, Entry>>,
    stop: CancellationToken,
}

/// Only this handle is shared with credential editors. There is no public getter.
#[derive(Clone, Default)]
pub struct RedisCredentials(Arc<Store>);

impl std::fmt::Debug for RedisCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisCredentials").finish_non_exhaustive()
    }
}

impl RedisCredentials {
    fn entries(&self) -> Result<MutexGuard<'_, HashMap<CredentialId, Entry>>, String> {
        let entries = self
            .0
            .entries
            .lock()
            .map_err(|_| "Redis session unavailable")?;
        if self.0.stop.is_cancelled() {
            return Err("Redis credential session closed".into());
        }
        Ok(entries)
    }

    pub fn available(&self, reference: &RedisCredentialRef) -> bool {
        self.entries().is_ok_and(|entries| {
            entries.get(&reference.id).is_some_and(|entry| {
                entry.reference == *reference && !entry.authorization.is_cancelled()
            })
        })
    }

    pub fn set(
        &self,
        reference: RedisCredentialRef,
        value: RedisAuthentication,
    ) -> Result<(), String> {
        reference.validate_for_save()?;
        if matches!(value, RedisAuthentication::None) {
            return Err("Use an explicit Redis ACL username and password".into());
        }
        value.validate().map_err(|error| error.to_string())?;
        let mut entries = self.entries()?;
        if entries.len() >= MAX_CREDENTIALS && !entries.contains_key(&reference.id) {
            return Err("Redis credential limit reached; clear unused credentials".into());
        }
        // Dropping the replaced entry invalidates all snapshots, including
        // pending TLS file reads, review dialogs and long-lived subscriptions.
        entries.insert(
            reference.id,
            Entry {
                reference,
                value,
                authorization: self.0.stop.child_token(),
            },
        );
        Ok(())
    }

    pub fn clear(&self, id: CredentialId) -> Result<(), String> {
        self.entries()?.remove(&id);
        Ok(())
    }

    pub fn clear_all(&self) -> Result<(), String> {
        self.entries()?.clear();
        Ok(())
    }

    pub(super) fn shutdown(&self) {
        self.0.stop.cancel();
        self.0
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    fn capture(
        &self,
        reference: &RedisCredentialRef,
    ) -> Result<(RedisAuthentication, CancellationToken), String> {
        let entries = self.entries()?;
        let entry = entries
            .get(&reference.id)
            .filter(|entry| entry.reference == *reference && !entry.authorization.is_cancelled())
            .ok_or("Redis session credentials unavailable; enter credentials for this reference")?;
        Ok((entry.value.clone(), entry.authorization.child_token()))
    }
}

pub fn connection_endpoint(
    input: &RedisDefinition,
    context: &TemplateContext,
) -> Result<String, String> {
    resolve(input, context).map(|(endpoint, _)| endpoint)
}

pub(super) fn resolve(
    input: &RedisDefinition,
    context: &TemplateContext,
) -> Result<(String, u32), String> {
    input.validate_for_save()?;
    // Validate the resolved literal IP, port and database. Both the ACL and
    // selected TLS profile must independently match the same resolved origin.
    let endpoint = context
        .resolve(&input.endpoint)
        .map_err(|_| "Could not resolve the Redis endpoint")?;
    let timeout_ms = context
        .resolve(&input.timeout_ms)
        .map_err(|_| "Could not resolve the Redis timeout")?
        .parse()
        .map_err(|_| "Timeout must be whole milliseconds")?;
    validate_endpoint(&endpoint, timeout_ms).map_err(|error| error.to_string())?;
    if let Some(selection) = &input.security {
        let origin = redis_tls_origin(&endpoint)?;
        if selection
            .authentication
            .as_ref()
            .is_some_and(|reference| reference.origin != origin)
        {
            return Err("Redis endpoint does not match the credential origin".into());
        }
    } else if !endpoint.starts_with("redis://") {
        return Err("Select an explicit Redis TLS profile for rediss://".into());
    }
    Ok((endpoint, timeout_ms))
}

pub(super) struct Owner {
    pub credentials: RedisCredentials,
    pub artifacts: Option<Arc<dyn ArtifactReader>>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.credentials.shutdown();
    }
}

impl Owner {
    pub(super) async fn prepare(
        &self,
        input: &RedisDefinition,
        context: &TemplateContext,
        options: &PreparationOptions,
        cancellation: &CancellationToken,
    ) -> Result<RedisConfig, String> {
        let stop = &self.credentials.0.stop;
        if stop.is_cancelled() || cancellation.is_cancelled() {
            return Err("Redis preparation cancelled".into());
        }
        let Some(selection) = &input.security else {
            return super::prepare_connection(input, context);
        };
        let (endpoint, timeout_ms) = resolve(input, context)?;
        let artifacts = self
            .artifacts
            .as_deref()
            .ok_or("Redis TLS artifact reader unavailable")?;
        let (authentication, authorization) = match &selection.authentication {
            Some(reference) => self.credentials.capture(reference)?,
            None => (RedisAuthentication::None, stop.child_token()),
        };
        let tls = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err("Redis preparation cancelled".into()),
            _ = authorization.cancelled() => return Err("Redis session changed during preparation".into()),
            result = crate::tls::prepare_tls(&selection.tls_profile, &endpoint, options, artifacts) =>
                result.map_err(|error| error.to_string())?,
        };
        let config = RedisConfig {
            endpoint,
            timeout_ms,
            security: Some(RedisSecurity {
                tls,
                authentication,
                authorization,
            }),
        };
        config.address().map_err(|error| error.to_string())?;
        Ok(config)
    }
}

pub(super) fn authorization(config: &RedisConfig) -> CancellationToken {
    config
        .security
        .as_ref()
        .map(|security| security.authorization.clone())
        .unwrap_or_default()
}
