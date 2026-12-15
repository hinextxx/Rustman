//! Runtime-only authorization validity and captured strict HTTP transport policy.
use crate::{TlsClientConfig, ProtocolError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct HttpCredentialGuard {
    check: Arc<dyn Fn() -> bool + Send + Sync>,
    invalidation: CancellationToken,
    deadline: Option<Instant>,
}

impl HttpCredentialGuard {
    pub fn new(check: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self::with_lifetime(check, CancellationToken::new(), None)
    }
    pub fn with_lifetime(
        check: impl Fn() -> bool + Send + Sync + 'static,
        invalidation: CancellationToken,
        deadline: Option<Instant>,
    ) -> Self {
        Self { check: Arc::new(check), invalidation, deadline }
    }
    /// Wakes even when the transport is idle. No polling task or token refresh.
    pub async fn invalidated(&self) {
        if self.check().is_err() { return; }
        let expiry = async {
            match self.deadline {
                Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = self.invalidation.cancelled() => {},
            _ = expiry => {},
        }
    }
    pub fn check(&self) -> Result<(), ProtocolError> {
        if !self.invalidation.is_cancelled()
            && self.deadline.is_none_or(|deadline| Instant::now() < deadline)
            && (self.check)() {
            Ok(())
        } else {
            Err(ProtocolError::InvalidConfiguration(
                "Session credentials expired, changed or cleared; authorize and reconnect".into(),
            ))
        }
    }
}
impl PartialEq for HttpCredentialGuard {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.check, &other.check)
    }
}
impl Eq for HttpCredentialGuard {}
impl std::fmt::Debug for HttpCredentialGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HttpCredentialGuard([runtime-only])")
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpSecurityConfig {
    pub tls: Option<TlsClientConfig>,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub session_auth: bool,
    #[serde(skip)]
    pub credential_guard: Option<HttpCredentialGuard>,
}

impl HttpSecurityConfig {
    pub async fn credentials_invalidated(&self) {
        if self.validate_credentials().is_err() { return; }
        if self.session_auth {
            if let Some(guard) = &self.credential_guard {
                guard.invalidated().await;
                return;
            }
        }
        std::future::pending::<()>().await;
    }
    pub fn validate_credentials(&self) -> Result<(), ProtocolError> {
        if !self.session_auth {
            return Ok(());
        }
        self.credential_guard
            .as_ref()
            .ok_or_else(|| {
                ProtocolError::InvalidConfiguration(
                    "Session authentication requires live application preparation".into(),
                )
            })?
            .check()
    }

}
impl std::fmt::Debug for HttpSecurityConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpSecurityConfig")
            .field("session_auth", &self.session_auth)
            .finish_non_exhaustive()
    }
}
