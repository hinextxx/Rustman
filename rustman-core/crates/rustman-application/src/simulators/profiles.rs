//! Independent saved network service definitions, never running instances or client requests.
use crate::{
    catalog::{WorkspaceCatalog, workspace_mutation},
    documents::{DocumentKey, StorageError},
    domain::{ServiceProfileId, WorkspaceId},
    records::{RecordMutation, RecordQuery, RecordRevision, RecordStoreHandle},
    simulator::{SimulatorConfig, SimulatorKind, SimulatorProfile},
};
use serde::{Deserialize, Serialize};
pub const MAX_PROFILES: usize = 16;
pub const MAX_PROFILE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_LIBRARY_BYTES: usize = 3 * 1024 * 1024;
const KINDS: [SimulatorKind; 11] = [
    SimulatorKind::Http,
    SimulatorKind::WebSocket,
    SimulatorKind::Graphql,
    SimulatorKind::Sse,
    SimulatorKind::SocketIo,
    SimulatorKind::Mqtt,
    SimulatorKind::Tcp,
    SimulatorKind::Udp,
    SimulatorKind::OAuth,
    SimulatorKind::Grpc,
    SimulatorKind::Coap,
];
fn slug(kind: SimulatorKind) -> &'static str {
    match kind {
        SimulatorKind::Http => "http",
        SimulatorKind::WebSocket => "websocket",
        SimulatorKind::Graphql => "graphql",
        SimulatorKind::Sse => "sse",
        SimulatorKind::SocketIo => "socketio",
        SimulatorKind::Mqtt => "mqtt",
        SimulatorKind::Tcp => "tcp",
        SimulatorKind::Udp => "udp",
        SimulatorKind::OAuth => "oauth",
        SimulatorKind::Grpc => "grpc",
        SimulatorKind::Coap => "coap",
    }
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedServiceProfile {
    pub id: ServiceProfileId,
    pub profile: SimulatorProfile,
}
impl std::fmt::Debug for SavedServiceProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedServiceProfile")
            .field("id", &self.id)
            .field("kind", &self.profile.kind)
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Debug, Default)]
pub struct SavedServiceProfiles {
    pub revision: Option<RecordRevision>,
    pub entries: Vec<SavedServiceProfile>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    workspace: WorkspaceId,
    kind: SimulatorKind,
    entries: Vec<SavedServiceProfile>,
}
pub fn validate(kind: SimulatorKind, entries: &[SavedServiceProfile]) -> Result<(), StorageError> {
    let invalid = |message: &str| StorageError::InvalidInput(message.into());
    if entries.len() > MAX_PROFILES {
        return Err(invalid("Save at most 16 profiles per protocol"));
    }
    let mut names = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    let mut total = 0;
    for entry in entries {
        let profile = &entry.profile;
        if profile.kind != kind || matches!(profile.config, SimulatorConfig::Basic) {
            return Err(invalid(
                "Saved service profiles require an explicit configuration of the selected protocol",
            ));
        }
        if profile.name != profile.name.trim()
            || profile.name.chars().any(char::is_control)
            || !names.insert(&profile.name)
            || !ids.insert(entry.id)
        {
            return Err(invalid(
                "Use distinct profile identities and trimmed, unique names without controls",
            ));
        }
        profile
            .validate()
            .map_err(|error| invalid(&error.user_message()))?;
        let bytes = serde_json::to_vec(entry)
            .map_err(|_| StorageError::InvalidDocument)?
            .len();
        total += bytes;
        if bytes > MAX_PROFILE_BYTES || total > MAX_LIBRARY_BYTES {
            return Err(invalid(
                "Saved profiles allow 2 MiB encoded each and 3 MiB per protocol",
            ));
        }
    }
    Ok(())
}
#[derive(Clone)]
pub struct ServiceProfileRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}
impl ServiceProfileRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }
    fn namespace(&self) -> String {
        format!("native-network-service-profiles/{}", self.workspace)
    }
    fn key(&self, kind: SimulatorKind) -> DocumentKey {
        DocumentKey::new(self.namespace(), slug(kind)).unwrap()
    }
    pub async fn load(&self, kind: SimulatorKind) -> Result<SavedServiceProfiles, StorageError> {
        let catalog = WorkspaceCatalog::new(self.records.clone());
        let before = catalog.workspace(self.workspace).await?;
        let records = self.records.read(&[self.key(kind)]).await?;
        let [record] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let revision = record.as_ref().map(|record| record.revision);
        let entries = match record.as_ref().and_then(|record| record.value.as_deref()) {
            None => Vec::new(),
            Some(value) => {
                if value.len() > MAX_LIBRARY_BYTES + 2048 {
                    return Err(StorageError::InvalidDocument);
                }
                let document: Document =
                    serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
                if document.version != 1
                    || document.workspace != self.workspace
                    || document.kind != kind
                    || document.entries.is_empty()
                {
                    return Err(StorageError::InvalidDocument);
                }
                // A saved definition is a current-format record, not a permissive import.
                // Reject unknown/omitted fields that nested fixture DTO defaults would erase.
                let source: serde_json::Value =
                    serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
                if serde_json::to_value(&document).map_err(|_| StorageError::InvalidDocument)?
                    != source
                {
                    return Err(StorageError::InvalidDocument);
                }
                validate(kind, &document.entries).map_err(|_| StorageError::InvalidDocument)?;
                document.entries
            }
        };
        if catalog.workspace(self.workspace).await?.revision != before.revision {
            return Err(StorageError::Conflict);
        }
        Ok(SavedServiceProfiles { revision, entries })
    }
    pub async fn save(
        &self,
        kind: SimulatorKind,
        expected: Option<RecordRevision>,
        entries: Vec<SavedServiceProfile>,
    ) -> Result<SavedServiceProfiles, StorageError> {
        validate(kind, &entries)?;
        let scope = WorkspaceCatalog::new(self.records.clone())
            .workspace(self.workspace)
            .await?;
        if self.load(kind).await?.revision != expected {
            return Err(StorageError::Conflict);
        }
        let value = if entries.is_empty() {
            None
        } else {
            Some(
                serde_json::to_string(&Document {
                    version: 1,
                    workspace: self.workspace,
                    kind,
                    entries: entries.clone(),
                })
                .map_err(|_| StorageError::InvalidDocument)?,
            )
        };
        let result = self
            .records
            .commit(&[
                workspace_mutation(&scope)?,
                RecordMutation {
                    key: self.key(kind),
                    expected_revision: expected,
                    value,
                },
            ])
            .await?;
        let [_, revision] = result.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        Ok(SavedServiceProfiles {
            revision: Some(*revision),
            entries,
        })
    }
    pub(crate) async fn validate_all(&self) -> Result<(), StorageError> {
        let namespace = self.namespace();
        let mut after = None;
        let mut seen = std::collections::HashSet::new();
        loop {
            let page = self
                .records
                .list(&RecordQuery {
                    namespace: namespace.clone(),
                    after: after.clone(),
                    limit: 16,
                })
                .await?;
            for (key, _) in page.records {
                if key.namespace() != namespace
                    || !seen.insert(key.key().to_owned())
                    || seen.len() > KINDS.len()
                {
                    return Err(StorageError::InvalidDocument);
                }
                let kind = KINDS
                    .into_iter()
                    .find(|kind| slug(*kind) == key.key())
                    .ok_or(StorageError::InvalidDocument)?;
                self.load(kind).await?;
            }
            match page.next {
                None => return Ok(()),
                Some(next) if after.as_ref().is_none_or(|old| next > *old) => after = Some(next),
                _ => return Err(StorageError::InvalidDocument),
            }
        }
    }
}
