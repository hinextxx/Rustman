//! Persistent workspace metadata; no UI indices, files, transport clients, or secret logging.
use crate::{CollectionId, EnvironmentEntryId, EnvironmentId, RequestId, WorkspaceId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_COLLECTION_DEPTH: usize = 32;
pub const MAX_ENVIRONMENT_ENTRIES: usize = 1024;

pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() || name.len() > 512 {
        return Err("Name must contain 1 to 512 bytes");
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tls_profiles: Vec<crate::tls::TlsProfile>,
    pub id: WorkspaceId,
    pub name: String,
    pub selected_environment: Option<EnvironmentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<WorkspaceNetworkSettings>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceNetworkSettings {
    pub http_proxy: String,
    pub https_proxy: String,
}

impl std::fmt::Debug for WorkspaceNetworkSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceNetworkSettings").finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    pub id: CollectionId,
    pub workspace_id: WorkspaceId,
    pub parent_id: Option<CollectionId>,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub id: EnvironmentId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub entries: Vec<EnvironmentEntry>,
}

impl std::fmt::Debug for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Environment")
            .field("id", &self.id)
            .field("entry_count", &self.entries.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentEntry {
    pub id: EnvironmentEntryId,
    pub key: String,
    pub value: String,
    pub enabled: bool,
}

impl Environment {
    pub fn validate(&self) -> Result<(), &'static str> {
        validate_name(&self.name)?;
        if self.entries.len() > MAX_ENVIRONMENT_ENTRIES {
            return Err("Environment entry limit exceeded");
        }
        let mut ids = HashSet::new();
        let mut keys = HashSet::new();
        for entry in &self.entries {
            validate_name(&entry.key)?;
            if !ids.insert(entry.id) || !keys.insert(entry.key.trim()) {
                return Err("Environment entry identities and trimmed keys must be unique");
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Member {
    Collection { id: CollectionId },
    Request { id: RequestId },
}
impl Member {
    pub fn key(&self) -> String {
        match self {
            Self::Collection { id } => format!("c/{id}"),
            Self::Request { id } => format!("r/{id}"),
        }
    }
}
