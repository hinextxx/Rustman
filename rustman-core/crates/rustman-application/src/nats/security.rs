//! Bounded session credentials and scoped connection preparation, independent of GUI/storage.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use rustman_domain::{
    CredentialId,
    request::{NatsAuthenticationKind, NatsCredentialRef, NatsDefinition},
};
use rustman_protocol_api::{matches_tls_scope, nats::*, nats_tls_origin};
use tokio_util::sync::CancellationToken;

use crate::{
    environment::TemplateContext,
    preparation::{ArtifactReader, PreparationOptions},
};

const MAX_CREDENTIALS: usize = 128;

struct Entry {
    reference: NatsCredentialRef,
    value: NatsAuthentication,
    invalidated: CancellationToken,
}

#[derive(Default)]
struct Store {
    entries: Mutex<HashMap<CredentialId, Entry>>,
}
impl Drop for Store {
    fn drop(&mut self) {
        if let Ok(entries) = self.entries.lock() {
            for entry in entries.values() {
                entry.invalidated.cancel();
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct NatsCredentials(Arc<Store>);

impl NatsCredentials {
    pub fn available(&self, reference: &NatsCredentialRef) -> bool {
        self.0.entries.lock().is_ok_and(|entries| {
            entries.get(&reference.id).is_some_and(|entry| {
                entry.reference == *reference && !entry.invalidated.is_cancelled()
            })
        })
    }

    pub fn set(
        &self,
        reference: NatsCredentialRef,
        value: NatsAuthentication,
    ) -> Result<(), String> {
        let kind = match &value {
            NatsAuthentication::Token(_) => NatsAuthenticationKind::Token,
            NatsAuthentication::UserPassword { .. } => NatsAuthenticationKind::UserPassword,
            NatsAuthentication::NKey(_) => NatsAuthenticationKind::NKey,
            NatsAuthentication::None => {
                return Err("No credentials are needed for anonymous TLS".into());
            }
        };
        if reference.kind != kind
            || reference.origin.len() > 2048
            || nats_tls_origin(&reference.origin).ok().as_deref() != Some(&reference.origin)
        {
            return Err(
                "NATS credentials require a matching method and exact canonical TLS origin".into(),
            );
        }
        value.validate().map_err(|error| error.to_string())?;
        let mut entries = self
            .0
            .entries
            .lock()
            .map_err(|_| "NATS credential session unavailable")?;
        if entries.len() >= MAX_CREDENTIALS && !entries.contains_key(&reference.id) {
            return Err("NATS credential limit reached; clear unused session credentials".into());
        }
        if let Some(previous) = entries.insert(
            reference.id,
            Entry {
                reference,
                value,
                invalidated: CancellationToken::new(),
            },
        ) {
            previous.invalidated.cancel();
        }
        Ok(())
    }

    pub fn clear(&self, id: CredentialId) -> Result<(), String> {
        let mut entries = self
            .0
            .entries
            .lock()
            .map_err(|_| "NATS credential session unavailable")?;
        if let Some(entry) = entries.remove(&id) {
            entry.invalidated.cancel();
        }
        Ok(())
    }

    pub fn clear_all(&self) -> Result<(), String> {
        let mut entries = self
            .0
            .entries
            .lock()
            .map_err(|_| "NATS credential session unavailable")?;
        for entry in entries.values() {
            entry.invalidated.cancel();
        }
        entries.clear();
        Ok(())
    }

    fn capture(
        &self,
        reference: &NatsCredentialRef,
        endpoint: &str,
    ) -> Result<(NatsAuthentication, CancellationToken), String> {
        if !matches_tls_scope(&reference.origin, endpoint) {
            return Err("NATS endpoint does not match the credential origin".into());
        }
        let entries = self
            .0
            .entries
            .lock()
            .map_err(|_| "NATS credential session unavailable")?;
        let entry = entries
            .get(&reference.id)
            .filter(|entry| entry.reference == *reference && !entry.invalidated.is_cancelled())
            .ok_or("NATS session credentials unavailable; enter credentials for this reference")?;
        Ok((entry.value.clone(), entry.invalidated.clone()))
    }
}

/// Opaque, single-use preparation; callers cannot detach material from its revocation guard.
pub struct PreparedNatsConnection {
    pub(super) config: NatsConfig,
    pub(super) authorization: CancellationToken,
}

impl std::fmt::Debug for PreparedNatsConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedNatsConnection")
            .finish_non_exhaustive()
    }
}

pub async fn prepare_secure_connection(
    definition: &NatsDefinition,
    credentials: &NatsCredentials,
    context: &TemplateContext,
    options: &PreparationOptions,
    artifacts: &dyn ArtifactReader,
) -> Result<PreparedNatsConnection, String> {
    definition.validate_for_save()?;
    let selection = definition
        .security
        .as_ref()
        .ok_or("Select a NATS TLS profile before secure Connect")?;
    let endpoint = context
        .resolve(&definition.endpoint)
        .map_err(|_| "Could not resolve the NATS endpoint template")?;
    if endpoint.len() > 2048 || !(100..=30_000).contains(&definition.timeout_ms) {
        return Err("NATS endpoint or timeout exceeds its execution limit".into());
    }
    nats_tls_origin(&endpoint)?;
    let (authentication, authorization) = match &selection.authentication {
        Some(reference) => credentials.capture(reference, &endpoint)?,
        None => (NatsAuthentication::None, CancellationToken::new()),
    };
    let tls = crate::tls::prepare_tls(&selection.tls_profile, &endpoint, options, artifacts)
        .await
        .map_err(|error| error.to_string())?;
    if authorization.is_cancelled() {
        return Err("NATS credentials changed while preparing; explicitly connect again".into());
    }
    let config = NatsConfig {
        endpoint,
        timeout_ms: definition.timeout_ms,
        security: Some(NatsSecurity {
            tls,
            authentication,
        }),
    };
    config.validate().map_err(|error| error.to_string())?;
    Ok(PreparedNatsConnection {
        config,
        authorization,
    })
}
