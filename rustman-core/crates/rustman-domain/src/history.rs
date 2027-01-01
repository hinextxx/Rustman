//! Archived input and observed metadata, not an executable or live response object.
use crate::{request::RequestDefinition, ExecutionId, MigrationId, WorkspaceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryEntry {
    pub id: ExecutionId,
    pub workspace_id: WorkspaceId,
    pub created_at_ms: i64,
    pub starred: bool,
    pub request: RequestDefinition,
    /// Preserve the original text; do not invent a status code or duration precision.
    pub status_text: Option<String>,
    pub duration_text: Option<String>,
    pub origin: HistoryOrigin,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum HistoryOrigin {
    Imported {
        migration_id: MigrationId,
        source_id: ExecutionId,
        source_index: usize,
    },
    Native,
}
impl std::fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}
impl HistoryEntry {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.request.validate_for_save()?;
        self.validate_identity()
    }

    pub fn validate_for_open(&self) -> Result<(), &'static str> {
        self.request.validate_for_open()?;
        self.validate_identity()
    }

    fn validate_identity(&self) -> Result<(), &'static str> {
        if [self.id.to_string(), self.workspace_id.to_string()]
            .iter()
            .any(|id| id == "00000000-0000-0000-0000-000000000000")
        {
            return Err("Archive identities must not be nil");
        }
        if let HistoryOrigin::Imported {
            migration_id,
            source_id,
            ..
        } = self.origin
        {
            if [migration_id.to_string(), source_id.to_string()]
                .iter()
                .any(|id| id == "00000000-0000-0000-0000-000000000000")
            {
                return Err("Archive origin identities must not be nil");
            }
        }
        Ok(())
    }
}
