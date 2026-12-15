//! Installation-owned selection, separate from native roots and legacy activation receipts.
use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use rustman_domain::{CommandId, WorkspaceId};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

const VERSION: u32 = 1;
const MAX_BYTES: usize = 16 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceSelection {
    pub command_id: CommandId,
    pub workspace_id: WorkspaceId,
    pub directory: PathBuf,
}

impl std::fmt::Debug for WorkspaceSelection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceSelection")
            .field("command_id", &self.command_id)
            .field("workspace_id", &self.workspace_id)
            .finish_non_exhaustive()
    }
}

impl WorkspaceSelection {
    /// The owning host must canonicalize and validate the directory and hold its lease.
    /// A restored directory can share WorkspaceId with its source; compare the entire value.
    pub fn new(workspace_id: WorkspaceId, directory: PathBuf) -> Result<Self, StorageError> {
        validate_directory(&directory)?;
        Ok(Self {
            command_id: CommandId::new(),
            workspace_id,
            directory,
        })
    }
}

fn validate_directory(path: &Path) -> Result<(), StorageError> {
    if !path.is_absolute()
        || path
            .to_str()
            .is_none_or(|s| s.len() > 8192 || s.contains('\0'))
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
    {
        return Err(StorageError::InvalidInput(
            "Workspace selection requires a canonical absolute directory".into(),
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedWorkspaceSelection {
    pub revision: RecordRevision,
    pub value: WorkspaceSelection,
}

#[derive(Debug, thiserror::Error)]
pub enum SelectionPublicationError {
    #[error("Workspace selection was rejected: {0}")]
    Rejected(StorageError),
    #[error("Workspace selection acknowledgment is uncertain; retain both owners and resolve before continuing: {0}")]
    Uncertain(StorageError),
}

#[derive(Clone)]
pub struct WorkspaceSelectionRepository {
    installation_records: RecordStoreHandle,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionDocument {
    version: u32,
    selection: WorkspaceSelection,
}

impl WorkspaceSelectionRepository {
    pub fn new(installation_records: RecordStoreHandle) -> Self {
        Self {
            installation_records,
        }
    }

    pub async fn load(&self) -> Result<Option<VersionedWorkspaceSelection>, StorageError> {
        let mut rows = self.installation_records.read(&[key()]).await?;
        if rows.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid workspace selection response".into(),
            ));
        }
        let Some(row) = rows.pop().flatten() else {
            return Ok(None);
        };
        let value = row.value.ok_or(StorageError::InvalidDocument)?;
        if value.len() > MAX_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let document: SelectionDocument =
            serde_json::from_str(&value).map_err(|_| StorageError::InvalidDocument)?;
        if document.version != VERSION {
            return Err(StorageError::InvalidDocument);
        }
        validate_directory(&document.selection.directory)
            .map_err(|_| StorageError::InvalidDocument)?;
        Ok(Some(VersionedWorkspaceSelection {
            revision: row.revision,
            value: document.selection,
        }))
    }

    /// Exactly one CAS is attempted. A lost or malformed ACK is reconciled by readback,
    /// never by replaying the mutation. An unresolved result is not permission to switch.
    pub async fn publish(
        &self,
        selection: WorkspaceSelection,
        expected: Option<RecordRevision>,
    ) -> Result<VersionedWorkspaceSelection, SelectionPublicationError> {
        use SelectionPublicationError::Rejected;
        validate_directory(&selection.directory).map_err(Rejected)?;
        let value = serde_json::to_string(&SelectionDocument {
            version: VERSION,
            selection: selection.clone(),
        })
        .map_err(|_| Rejected(StorageError::InvalidDocument))?;
        if value.len() > MAX_BYTES {
            return Err(Rejected(StorageError::InvalidDocument));
        }
        let result = self
            .installation_records
            .commit(&[RecordMutation {
                key: key(),
                expected_revision: expected,
                value: Some(value),
            }])
            .await;
        match result {
            Ok(revisions) if revisions.len() == 1 && Some(revisions[0]) != expected => {
                Ok(VersionedWorkspaceSelection {
                    revision: revisions[0],
                    value: selection,
                })
            }
            Err(error @ (StorageError::Conflict | StorageError::Busy)) => Err(Rejected(error)),
            _ => self.resolve(&selection, expected).await,
        }
    }

    pub async fn resolve(
        &self,
        attempted: &WorkspaceSelection,
        expected: Option<RecordRevision>,
    ) -> Result<VersionedWorkspaceSelection, SelectionPublicationError> {
        match self.load().await {
            Ok(Some(receipt))
                if receipt.value == *attempted && Some(receipt.revision) != expected =>
            {
                Ok(receipt)
            }
            Ok(_) => Err(SelectionPublicationError::Uncertain(StorageError::Conflict)),
            Err(error) => Err(SelectionPublicationError::Uncertain(error)),
        }
    }
}

fn key() -> DocumentKey {
    DocumentKey::new("native-workspace-selection", "current").expect("static selection key")
}
