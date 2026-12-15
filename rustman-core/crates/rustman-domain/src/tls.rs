//! Saved certificate references only; key material is never a workspace value.
use crate::TlsProfileId;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsProfile {
    pub id: TlsProfileId,
    pub name: String,
    pub enabled: bool,
    pub origin: String,
    pub ca_file: Option<String>,
    pub client: Option<TlsClientFiles>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsClientFiles {
    pub certificate_file: String,
    pub private_key_file: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TlsProfileRef {
    Profile { id: TlsProfileId },
    Unavailable,
}
impl std::fmt::Debug for TlsProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsProfile")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}
