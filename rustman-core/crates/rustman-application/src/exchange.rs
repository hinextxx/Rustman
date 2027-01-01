//! Portable saved inputs. This format never contains runtime or database identities.
use crate::{documents::StorageError, records::RecordMutation};
use rustman_domain::{catalog::validate_name, request::RequestDefinition, WorkspaceId};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

mod policy;
mod selection;
pub use selection::{CollectionExportScope, PreparedCollectionExport};
pub(crate) use policy::exclude_credentials;

pub const MAX_EXCHANGE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_EXCHANGE_MUTATIONS: usize = 1024;
pub const EXCHANGE_WARNING: &str = "Review before sharing or sending: URLs, bodies, scripts, notes, arbitrary headers and file paths can contain secrets. Local file contents are not included. Import never sends requests or runs scripts.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialPolicy {
    Exclude,
    Include,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Reject,
    ImportAsCopies,
}

#[derive(Clone, Debug)]
pub struct ExchangePreview {
    pub profiles: usize,
    pub requirements: Vec<String>,
    pub collections: usize,
    pub requests: usize,
    pub environments: usize,
    pub changes: Vec<String>,
    pub credentials_included: bool,
}

/// A validated, single-use transaction. Values are deliberately absent from Debug.
pub struct ExchangePlan {
    pub preview: ExchangePreview,
    pub(crate) workspace: WorkspaceId,
    pub(crate) mutations: Vec<RecordMutation>,
    pub(crate) imported: ImportedIds,
}

pub(crate) struct ImportedIds {
    pub collections: HashMap<u32, rustman_domain::CollectionId>,
    pub requests: Vec<rustman_domain::RequestId>,
    pub environments: Vec<rustman_domain::EnvironmentId>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeDocument {
    pub format: String,
    pub version: u32,
    pub credentials_included: bool,
    pub collections: Vec<ExchangeCollection>,
    pub requests: Vec<ExchangeRequest>,
    pub environments: Vec<ExchangeEnvironment>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeCollection {
    pub id: u32,
    pub parent: Option<u32>,
    pub name: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeRequest {
    pub collection: Option<u32>,
    pub definition: RequestDefinition,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeEnvironment {
    pub name: String,
    pub entries: Vec<ExchangeEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeEntry {
    pub key: String,
    pub value: String,
    pub enabled: bool,
}

impl ExchangeDocument {
    pub(crate) fn parse(input: &str) -> Result<Self, StorageError> {
        if input.len() > MAX_EXCHANGE_BYTES {
            return Err(invalid("Native exchange file exceeds 2 MiB"));
        }
        let mut document: Self = serde_json::from_str(input)
            .map_err(|_| invalid("Invalid native exchange JSON or unknown fields"))?;
        document.invalidate_local_tls();
        document.validate()?;
        Ok(document)
    }

    pub(crate) fn invalidate_local_tls(&mut self) {
        for request in &mut self.requests {
            if let rustman_domain::request::ProtocolDefinition::Redis(redis) = &mut request.definition.protocol {
                if let Some(security) = &mut redis.security { security.invalidate_local_references(); }
            }
            if let rustman_domain::request::ProtocolDefinition::Nats(nats) = &mut request.definition.protocol {
                if let Some(security) = &mut nats.security { security.invalidate_local_references(); }
            }
            if let rustman_domain::request::ProtocolDefinition::Tcp(socket) = &mut request.definition.protocol {
                if socket.tls_profile.is_some() { socket.tls_profile = Some(rustman_domain::tls::TlsProfileRef::Unavailable); }
            }
            if let rustman_domain::request::ProtocolDefinition::Mqtt(mqtt) =
                &mut request.definition.protocol
            {
                if mqtt.tls_profile.is_some() {
                    mqtt.tls_profile = Some(rustman_domain::tls::TlsProfileRef::Unavailable);
                }
            }
            if let Some(security) = request.definition.protocol.http_security_mut() {
                security.invalidate_local_references();
            }
            if let rustman_domain::request::ProtocolDefinition::Http(http) =
                &mut request.definition.protocol
            {
                if let rustman_domain::request::Authorization::OAuth(config) = &mut http.auth {
                    config.credential = rustman_domain::CredentialId::new();
                    if config.token_tls_profile.is_some() {
                        config.token_tls_profile =
                            Some(rustman_domain::tls::TlsProfileRef::Unavailable);
                    }
                }
                if let rustman_domain::request::Authorization::ApiKey(config) = &mut http.auth {
                    config.credential = rustman_domain::CredentialId::new();
                }
                if http.tls_profile.is_some() {
                    http.tls_profile = Some(rustman_domain::tls::TlsProfileRef::Unavailable);
                }
            }
        }
    }
    pub(crate) fn encode(&self) -> Result<String, StorageError> {
        self.validate()?;
        let json = serde_json::to_string_pretty(self)
            .map_err(|_| invalid("Could not encode native exchange"))?;
        if json.len() > MAX_EXCHANGE_BYTES {
            return Err(invalid("Native exchange file exceeds 2 MiB"));
        }
        Ok(json)
    }

    pub(crate) fn validate(&self) -> Result<(), StorageError> {
        if self.format != "rustman-collections" || self.version != 1 {
            return Err(invalid("Unsupported native exchange format/version"));
        }
        let count =
            1 + self.collections.len() * 2 + self.requests.len() * 3 + self.environments.len();
        if count <= 1 || count > MAX_EXCHANGE_MUTATIONS {
            return Err(invalid(
                "Exchange is empty or exceeds the 1024-record atomic import limit",
            ));
        }
        let mut parents = HashMap::new();
        for collection in &self.collections {
            validate_name(&collection.name).map_err(invalid)?;
            if parents.insert(collection.id, collection.parent).is_some() {
                return Err(invalid("Duplicate collection reference"));
            }
        }
        for collection in &self.collections {
            let mut next = Some(collection.id);
            let mut visited = HashSet::new();
            while let Some(id) = next {
                if !visited.insert(id)
                    || visited.len() > rustman_domain::catalog::MAX_COLLECTION_DEPTH
                {
                    return Err(invalid("Cyclic or excessive collection depth"));
                }
                next = *parents
                    .get(&id)
                    .ok_or_else(|| invalid("Missing parent collection"))?;
            }
        }
        for request in &self.requests {
            if request
                .collection
                .is_some_and(|id| !parents.contains_key(&id))
            {
                return Err(invalid("Request references a missing collection"));
            }
            request.definition.validate_for_save().map_err(invalid)?;
        }
        for environment in &self.environments {
            validate_name(&environment.name).map_err(invalid)?;
            if environment.entries.len() > rustman_domain::catalog::MAX_ENVIRONMENT_ENTRIES {
                return Err(invalid("Environment entry limit exceeded"));
            }
            let mut keys = HashSet::new();
            for entry in &environment.entries {
                validate_name(&entry.key).map_err(invalid)?;
                if !keys.insert(entry.key.trim()) {
                    return Err(invalid("Duplicate environment key"));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn apply_policy(&mut self, policy: CredentialPolicy) {
        self.credentials_included = policy == CredentialPolicy::Include;
        if policy == CredentialPolicy::Exclude {
            for request in &mut self.requests {
                policy::exclude_credentials(&mut request.definition);
            }
            for environment in &mut self.environments {
                for entry in &mut environment.entries {
                    entry.value.clear();
                    entry.enabled = false;
                }
            }
        }
    }
}

pub(crate) fn invalid(message: &str) -> StorageError {
    StorageError::InvalidInput(message.into())
}
