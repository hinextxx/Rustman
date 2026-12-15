//! OAuth port: typed configuration in, bounded ephemeral tokens out.
pub use rustman_domain::authentication::{OAuthClientAuthentication, OAuthConfig, OAuthGrant};
use zeroize::Zeroizing;

pub struct OAuthTokenRequest {
    pub operation: OAuthOperation,
    pub config: OAuthConfig,
    pub client_secret: Option<Zeroizing<String>>,
    pub connection: crate::HttpConnectionConfig,
}
pub struct OAuthTokens {
    pub access_token: Zeroizing<String>,
    pub refresh_token: Option<Zeroizing<String>>,
    pub expires_in: Option<std::time::Duration>,
}
impl std::fmt::Debug for OAuthTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthTokens").finish_non_exhaustive()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OAuthError {
    #[error("OAuth configuration is invalid")]
    InvalidConfiguration,
    #[error("OAuth credentials or grant were rejected")]
    Rejected,
    #[error("OAuth server returned an invalid or oversized token response")]
    InvalidResponse,
    #[error("OAuth connection failed; check endpoint, proxy and certificate trust")]
    Transport,
    #[error("OAuth authorization canceled")]
    Cancelled,
    #[error("OAuth authorization timed out")]
    TimedOut,
}
#[async_trait::async_trait]
pub trait OAuthTransport: Send + Sync {
    async fn exchange(
        &self,
        request: OAuthTokenRequest,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<OAuthTokens, OAuthError>;
}

#[derive(Clone, Default)]
pub enum OAuthOperation {
    #[default]
    Acquire,
    Refresh(Zeroizing<String>),
}
#[derive(Clone)]
pub struct OAuthBrowserLaunch(String);
impl OAuthBrowserLaunch {
    pub fn new(url: String) -> Self {
        Self(url)
    }
    pub fn url(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for OAuthBrowserLaunch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OAuthBrowserLaunch(<redacted>)")
    }
}
#[async_trait::async_trait]
pub trait OAuthBrowser: Send + Sync {
    async fn open(&self, launch: OAuthBrowserLaunch) -> Result<(), OAuthError>;
}
