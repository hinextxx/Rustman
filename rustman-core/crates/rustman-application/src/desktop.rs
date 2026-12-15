//! Versioned desktop recovery state. Presentation preferences stay opaque to the application.
use crate::{
    catalog::WorkspaceCatalog,
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use rustman_domain::{DraftId, MigrationId, RequestId, WorkspaceId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

const VERSION: u32 = 1;
const MAX_TABS: usize = 1_024;
const MAX_PREFERENCES: usize = 256;
const MAX_PREFERENCE_BYTES: usize = 16 * 1024;
const MAX_OPAQUE_HOST_STATE_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopTab {
    pub request_id: RequestId,
    pub recovery_draft: Option<DraftId>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopState {
    pub workspace_id: WorkspaceId,
    pub open_requests: Vec<DesktopTab>,
    pub active_request: Option<RequestId>,
    pub preferences: BTreeMap<String, String>,
    /// Exact bounded host state retained during migration. The application never interprets it.
    pub opaque_host_state: Option<String>,
}

impl std::fmt::Debug for DesktopState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopState")
            .field("workspace_id", &self.workspace_id)
            .field("open_requests", &self.open_requests)
            .field("active_request", &self.active_request)
            .field("preferences", &self.preferences)
            .field("has_opaque_host_state", &self.opaque_host_state.is_some())
            .finish()
    }
}

impl DesktopState {
    pub fn empty(workspace_id: WorkspaceId) -> Self {
        Self {
            workspace_id,
            open_requests: Vec::new(),
            active_request: None,
            preferences: BTreeMap::new(),
            opaque_host_state: None,
        }
    }

    pub fn validate(&self) -> Result<(), StorageError> {
        if self.open_requests.len() > MAX_TABS || self.preferences.len() > MAX_PREFERENCES {
            return Err(StorageError::InvalidInput(
                "Desktop recovery state exceeds its entity limit".into(),
            ));
        }
        let mut requests = HashSet::new();
        let mut drafts = HashSet::new();
        if self.open_requests.iter().any(|tab| {
            !requests.insert(tab.request_id)
                || tab
                    .recovery_draft
                    .is_some_and(|draft| !drafts.insert(draft))
        }) || self
            .active_request
            .is_some_and(|active| !requests.contains(&active))
        {
            return Err(StorageError::InvalidInput(
                "Desktop tabs contain duplicate or invalid references".into(),
            ));
        }
        if self.preferences.iter().any(|(key, value)| {
            key.trim().is_empty()
                || key.len() > 256
                || value.len() > MAX_PREFERENCE_BYTES
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        }) {
            return Err(StorageError::InvalidInput(
                "Desktop preference key or value is invalid".into(),
            ));
        }
        if self
            .opaque_host_state
            .as_ref()
            .is_some_and(|state| state.is_empty() || state.len() > MAX_OPAQUE_HOST_STATE_BYTES)
        {
            return Err(StorageError::InvalidInput(
                "Desktop host state is empty or exceeds 1 MiB".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedDesktopState {
    pub revision: RecordRevision,
    pub value: DesktopState,
}

#[derive(Clone)]
pub struct DesktopRepository {
    workspace_id: WorkspaceId,
    records: RecordStoreHandle,
}

impl DesktopRepository {
    pub fn new(workspace_id: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self {
            workspace_id,
            records,
        }
    }

    pub async fn load(&self) -> Result<Option<VersionedDesktopState>, StorageError> {
        let mut records = self.records.read(&[desktop_key(self.workspace_id)]).await?;
        if records.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid desktop state response".into(),
            ));
        }
        let Some(record) = records.pop().flatten() else {
            return Ok(None);
        };
        let Some(value) = record.value else {
            return Ok(None);
        };
        let document: DesktopDocument =
            serde_json::from_str(&value).map_err(|_| StorageError::InvalidDocument)?;
        if document.version != VERSION
            || document.state.workspace_id != self.workspace_id
            || document.state.validate().is_err()
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(Some(VersionedDesktopState {
            revision: record.revision,
            value: document.state,
        }))
    }

    pub async fn save(
        &self,
        state: &DesktopState,
        expected: Option<RecordRevision>,
    ) -> Result<VersionedDesktopState, StorageError> {
        if state.workspace_id != self.workspace_id {
            return Err(StorageError::InvalidInput(
                "Desktop state belongs to another workspace".into(),
            ));
        }
        state.validate()?;
        WorkspaceCatalog::new(self.records.clone())
            .workspace(self.workspace_id)
            .await?;
        let revisions = self
            .records
            .commit(&[desktop_mutation(state, expected)?])
            .await?;
        let [revision] = revisions.as_slice() else {
            return Err(StorageError::Protocol(
                "Invalid desktop state acknowledgment".into(),
            ));
        };
        Ok(VersionedDesktopState {
            revision: *revision,
            value: state.clone(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DesktopDocument {
    version: u32,
    migration_id: Option<MigrationId>,
    state: DesktopState,
}

pub(crate) fn imported_desktop_mutation(
    migration_id: MigrationId,
    state: &DesktopState,
) -> Result<RecordMutation, StorageError> {
    state.validate()?;
    encoded_mutation(state, Some(migration_id), None)
}

pub(crate) fn desktop_mutation(
    state: &DesktopState,
    expected: Option<RecordRevision>,
) -> Result<RecordMutation, StorageError> {
    state.validate()?;
    encoded_mutation(state, None, expected)
}

fn encoded_mutation(
    state: &DesktopState,
    migration_id: Option<MigrationId>,
    expected_revision: Option<RecordRevision>,
) -> Result<RecordMutation, StorageError> {
    let value = serde_json::to_string(&DesktopDocument {
        version: VERSION,
        migration_id,
        state: state.clone(),
    })
    .map_err(|_| StorageError::InvalidDocument)?;
    Ok(RecordMutation {
        key: desktop_key(state.workspace_id),
        expected_revision,
        value: Some(value),
    })
}

fn desktop_key(workspace_id: WorkspaceId) -> DocumentKey {
    DocumentKey::new("native-desktop", workspace_id.to_string())
        .expect("bounded workspace identity")
}
