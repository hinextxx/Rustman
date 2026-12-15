//! Persisted authentication configuration never contains session credentials.
use crate::CredentialId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "config",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum SessionAuthorization {
    ApiKey(ApiKeyAuth),
    OAuth(OAuthConfig),
}

impl SessionAuthorization {
    pub fn credential(&self) -> CredentialId {
        match self {
            Self::ApiKey(config) => config.credential,
            Self::OAuth(config) => config.credential,
        }
    }

    pub fn invalidate_local_references(&mut self) {
        match self {
            Self::ApiKey(config) => config.credential = CredentialId::new(),
            Self::OAuth(config) => {
                config.credential = CredentialId::new();
                if config.token_tls_profile.is_some() {
                    config.token_tls_profile = Some(crate::tls::TlsProfileRef::Unavailable);
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpSecurity {
    pub authentication: Option<SessionAuthorization>,
    pub tls_profile: Option<crate::tls::TlsProfileRef>,
    pub use_workspace_proxy: bool,
}

impl HttpSecurity {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn invalidate_local_references(&mut self) {
        if let Some(auth) = &mut self.authentication {
            auth.invalidate_local_references();
        }
        if self.tls_profile.is_some() {
            self.tls_profile = Some(crate::tls::TlsProfileRef::Unavailable);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyPlacement {
    Header,
    Query,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiKeyAuth {
    pub credential: CredentialId,
    pub key: String,
    pub placement: ApiKeyPlacement,
}

impl Default for ApiKeyAuth {
    fn default() -> Self {
        Self {
            credential: CredentialId::new(),
            key: "X-API-Key".into(),
            placement: ApiKeyPlacement::Header,
        }
    }
}

impl std::fmt::Debug for ApiKeyAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiKeyAuth")
            .field("placement", &self.placement)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthClientAuthentication {
    Basic,
    Body,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthGrant {
    #[default]
    ClientCredentials,
    AuthorizationCodePkce,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OAuthConfig {
    pub grant: OAuthGrant,
    pub authorization_url: String,
    pub credential: CredentialId,
    pub token_url: String,
    pub client_id: String,
    pub scopes: String,
    pub resource_origin: String,
    pub client_authentication: OAuthClientAuthentication,
    pub use_workspace_proxy: bool,
    pub token_tls_profile: Option<crate::tls::TlsProfileRef>,
}
impl Default for OAuthConfig {
    fn default() -> Self {
        Self {
            grant: OAuthGrant::ClientCredentials,
            authorization_url: String::new(),
            credential: CredentialId::new(),
            token_url: String::new(),
            client_id: String::new(),
            scopes: String::new(),
            resource_origin: String::new(),
            client_authentication: OAuthClientAuthentication::Basic,
            use_workspace_proxy: false,
            token_tls_profile: None,
        }
    }
}
impl std::fmt::Debug for OAuthConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthConfig").finish_non_exhaustive()
    }
}
