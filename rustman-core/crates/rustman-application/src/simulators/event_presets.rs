//! Service-owned payload definitions. Saving or loading never executes an event.
use crate::{
    catalog::{WorkspaceCatalog, workspace_mutation},
    documents::{DocumentKey, StorageError},
    domain::WorkspaceId,
    records::{RecordMutation, RecordQuery, RecordRevision, RecordStoreHandle},
    simulator::{LiveServiceEvent, SimulatorKind},
};
use serde::{Deserialize, Serialize};

pub const MAX_PRESETS: usize = 16;
pub const MAX_PRESET_BYTES: usize = 64 * 1024;
pub const MAX_LIBRARY_BYTES: usize = 256 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventPreset {
    pub name: String,
    pub event: LiveServiceEvent,
}
impl std::fmt::Debug for EventPreset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventPreset")
            .field("event", &self.event)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default)]
pub struct SavedEventPresets {
    pub revision: Option<RecordRevision>,
    pub entries: Vec<EventPreset>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    workspace: WorkspaceId,
    kind: SimulatorKind,
    entries: Vec<EventPreset>,
}

fn slug(kind: SimulatorKind) -> Result<&'static str, StorageError> {
    match kind {
        SimulatorKind::WebSocket => Ok("websocket"),
        SimulatorKind::Sse => Ok("sse"),
        SimulatorKind::SocketIo => Ok("socketio"),
        _ => Err(StorageError::InvalidInput(
            "This service has no manual event presets".into(),
        )),
    }
}

pub fn validate(kind: SimulatorKind, entries: &[EventPreset]) -> Result<(), StorageError> {
    slug(kind)?;
    if entries.len() > MAX_PRESETS {
        return Err(StorageError::InvalidInput(
            "Store at most 16 event presets per protocol".into(),
        ));
    }
    let mut names = std::collections::HashSet::new();
    let mut total = 0;
    for entry in entries {
        if entry.name.trim().is_empty()
            || entry.name != entry.name.trim()
            || entry.name.len() > 64
            || entry.name.chars().any(char::is_control)
            || !names.insert(&entry.name)
        {
            return Err(StorageError::InvalidInput(
                "Preset names must be distinct, trimmed, and 1..64 bytes without controls".into(),
            ));
        }
        entry
            .event
            .validate(kind)
            .map_err(|error| StorageError::InvalidInput(error.to_string()))?;
        if let LiveServiceEvent::SocketIo { message, .. } = &entry.event {
            crate::payloads::socketio_message(crate::payloads::PayloadEncoding::Json, message)
                .map_err(StorageError::InvalidInput)?;
        }
        let size = serde_json::to_vec(entry)
            .map_err(|_| StorageError::InvalidDocument)?
            .len();
        total += size;
        if size > MAX_PRESET_BYTES || total > MAX_LIBRARY_BYTES {
            return Err(StorageError::InvalidInput(
                "Encoded presets are limited to 64 KiB each and 256 KiB per protocol".into(),
            ));
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct EventPresetRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}
impl EventPresetRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }
    fn namespace(&self) -> String {
        format!("native-service-event-presets/{}", self.workspace)
    }
    fn key(&self, kind: SimulatorKind) -> Result<DocumentKey, StorageError> {
        DocumentKey::new(self.namespace(), slug(kind)?)
    }
    pub async fn load(&self, kind: SimulatorKind) -> Result<SavedEventPresets, StorageError> {
        let catalog = WorkspaceCatalog::new(self.records.clone());
        let before = catalog.workspace(self.workspace).await?;
        let rows = self.records.read(&[self.key(kind)?]).await?;
        let [record] = rows.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let revision = record.as_ref().map(|record| record.revision);
        let entries = match record.as_ref().and_then(|record| record.value.as_deref()) {
            None => Vec::new(),
            Some(value) => {
                if value.len() > MAX_LIBRARY_BYTES + 1024 {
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
                validate(kind, &document.entries).map_err(|_| StorageError::InvalidDocument)?;
                document.entries
            }
        };
        if catalog.workspace(self.workspace).await?.revision != before.revision {
            return Err(StorageError::Conflict);
        }
        Ok(SavedEventPresets { revision, entries })
    }
    pub async fn save(
        &self,
        kind: SimulatorKind,
        expected: Option<RecordRevision>,
        entries: Vec<EventPreset>,
    ) -> Result<SavedEventPresets, StorageError> {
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
                    key: self.key(kind)?,
                    expected_revision: expected,
                    value,
                },
            ])
            .await?;
        let [_, revision] = result.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        Ok(SavedEventPresets {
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
                    limit: 4,
                })
                .await?;
            for (key, _) in page.records {
                if key.namespace() != namespace
                    || !seen.insert(key.key().to_owned())
                    || seen.len() > 3
                {
                    return Err(StorageError::InvalidDocument);
                }
                let kind = match key.key() {
                    "websocket" => SimulatorKind::WebSocket,
                    "sse" => SimulatorKind::Sse,
                    "socketio" => SimulatorKind::SocketIo,
                    _ => return Err(StorageError::InvalidDocument),
                };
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
