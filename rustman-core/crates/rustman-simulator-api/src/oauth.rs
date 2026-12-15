//! Bounded, loopback-only development identity provider configuration.
use crate::SimulatorError;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthConsent {
    #[default]
    Prompt,
    Allow,
    Deny,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OAuthServerConfig {
    pub tls: Option<crate::HttpServerTlsFiles>,
    pub subscription_tenant: String,
    pub client_id: String,
    pub client_secret: String,
    pub public_client_id: String,
    pub api_key: String,
    pub access_ttl_seconds: u64,
    pub code_ttl_seconds: u64,
    pub refresh_ttl_seconds: u64,
    pub consent: OAuthConsent,
}

impl std::fmt::Debug for OAuthServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthServerConfig")
            .field("consent", &self.consent)
            .finish_non_exhaustive()
    }
}

impl Default for OAuthServerConfig {
    fn default() -> Self {
        Self {
            tls: None,
            subscription_tenant: String::new(),
            client_id: "rustman-cc".into(),
            client_secret: "rustman-secret".into(),
            public_client_id: "rustman-desktop".into(),
            api_key: "rustman-key".into(),
            access_ttl_seconds: 60,
            code_ttl_seconds: 120,
            refresh_ttl_seconds: 3600,
            consent: OAuthConsent::Prompt,
        }
    }
}

impl OAuthServerConfig {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        if let Some(tls) = &self.tls { tls.validate()?; }
        if self.subscription_tenant.len() > 128 || !self.subscription_tenant.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b)) {
            return Err(SimulatorError::InvalidConfiguration("Subscription tenant requires at most 128 unreserved ASCII characters".into()));
        }
        for value in [
            &self.client_id,
            &self.client_secret,
            &self.public_client_id,
            &self.api_key,
        ] {
            if value.is_empty()
                || value.len() > 128
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
            {
                return Err(SimulatorError::InvalidConfiguration("OAuth fixture identifiers and test secrets require 1-128 ASCII letters, digits, '-', '.', '_' or '~'".into()));
            }
        }
        if self.client_id == self.public_client_id {
            return Err(SimulatorError::InvalidConfiguration(
                "OAuth confidential and public client IDs must differ".into(),
            ));
        }
        if !(1..=3600).contains(&self.access_ttl_seconds)
            || !(1..=300).contains(&self.code_ttl_seconds)
            || !(1..=86400).contains(&self.refresh_ttl_seconds)
        {
            return Err(SimulatorError::InvalidConfiguration(
                "OAuth fixture lifetimes: access 1-3600 s, code 1-300 s, refresh 1-86400 s".into(),
            ));
        }
        Ok(())
    }
}
