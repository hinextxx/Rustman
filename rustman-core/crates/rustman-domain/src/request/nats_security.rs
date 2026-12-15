//! NATS credential references, never passwords, tokens or NKey seeds.
use crate::{CredentialId, tls::TlsProfileRef};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NatsAuthenticationKind {
    Token,
    UserPassword,
    NKey,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NatsCredentialRef {
    pub id: CredentialId,
    pub kind: NatsAuthenticationKind,
    pub origin: String,
}

impl std::fmt::Debug for NatsCredentialRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NatsCredentialRef")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NatsSecuritySelection {
    pub tls_profile: TlsProfileRef,
    pub authentication: Option<NatsCredentialRef>,
}

impl NatsSecuritySelection {
    pub fn validate_for_save(&self) -> Result<(), &'static str> {
        if let Some(reference) = &self.authentication {
            let address = reference
                .origin
                .strip_prefix("tls://")
                .filter(|_| reference.origin.len() <= 2048)
                .and_then(|value| value.parse::<std::net::SocketAddr>().ok())
                .filter(|address| address.port() != 0)
                .ok_or("NATS credential reference requires an exact tls://IP:port origin")?;
            if reference.origin != format!("tls://{address}") {
                return Err("NATS credential origin must be canonical");
            }
        }
        Ok(())
    }

    pub fn invalidate_local_references(&mut self) {
        self.tls_profile = TlsProfileRef::Unavailable;
        if let Some(reference) = &mut self.authentication {
            reference.id = CredentialId::new();
        }
    }
}
