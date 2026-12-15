//! Explicit, revision-fenced assignment of a captured value. No protocol execution.
use crate::{
    desktop_workspace::DesktopWorkspace,
    documents::StorageError,
    domain::{
        EnvironmentEntryId, EnvironmentId, RequestId, Revision, WorkspaceId,
        catalog::EnvironmentEntry,
        request::{InputRow, ProtocolDefinition},
    },
    records::RecordRevision,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableDestination {
    RequestDraft(RequestId),
    Environment(EnvironmentId),
}

#[derive(Clone)]
pub struct CapturedVariable {
    pub name: String,
    pub value: String,
}
impl std::fmt::Debug for CapturedVariable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapturedVariable")
            .field("bytes", &self.value.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
enum RevisionFence {
    Request(Revision),
    Environment(RecordRevision),
}

#[derive(Clone)]
pub struct VariableAssignmentPlan {
    workspace: WorkspaceId,
    destination: VariableDestination,
    revision: RevisionFence,
    name: String,
    value: String,
    target_name: String,
    replaces: bool,
    enabled: bool,
}
impl std::fmt::Debug for VariableAssignmentPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VariableAssignmentPlan")
            .field("destination", &self.destination)
            .field("replaces", &self.replaces)
            .finish_non_exhaustive()
    }
}
impl VariableAssignmentPlan {
    pub fn destination(&self) -> VariableDestination {
        self.destination
    }
    pub fn target_name(&self) -> &str {
        &self.target_name
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn replaces(&self) -> bool {
        self.replaces
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn value_bytes(&self) -> usize {
        self.value.len()
    }
}

fn invalid(message: &str) -> StorageError {
    StorageError::InvalidInput(message.into())
}

impl DesktopWorkspace {
    pub async fn preview_variable_assignment(
        &self,
        destination: VariableDestination,
        name: String,
        value: String,
    ) -> Result<VariableAssignmentPlan, StorageError> {
        let name = name.trim().to_string();
        if name.is_empty()
            || name.len() > 128
            || name
                .chars()
                .any(|ch| ch.is_control() || "{}<>".contains(ch))
            || value.len() > 16 * 1024
        {
            return Err(invalid(
                "Use a 1-128 byte variable name without template delimiters/control characters and a value up to 16 KiB",
            ));
        }
        let (revision, target_name, replaces, enabled) = match destination {
            VariableDestination::RequestDraft(id) => {
                let request = self.opened_request(id)?;
                if !matches!(request.definition.protocol, ProtocolDefinition::Http(_)) {
                    return Err(invalid("Choose an open REST request draft"));
                }
                let mut matches = request
                    .definition
                    .variables
                    .iter()
                    .filter(|row| row.key.trim() == name);
                let previous = matches.next();
                if matches.next().is_some() {
                    return Err(invalid(
                        "Duplicate variable names are ambiguous; remove the duplicates first",
                    ));
                }
                if previous.is_none() && request.definition.variables.len() >= 1024 {
                    return Err(invalid(
                        "Request variables exceed the 1024-row capture limit",
                    ));
                }
                (
                    RevisionFence::Request(request.edit_revision),
                    request.definition.name.clone(),
                    previous.is_some(),
                    previous.is_none_or(|row| row.enabled),
                )
            }
            VariableDestination::Environment(id) => {
                let projection = self.projection().await?;
                let environment = projection
                    .workspace
                    .environments
                    .iter()
                    .find(|env| env.value.id == id)
                    .ok_or(StorageError::NotFound)?;
                let previous = environment
                    .value
                    .entries
                    .iter()
                    .find(|row| row.key.trim() == name);
                if previous.is_none()
                    && environment.value.entries.len()
                        >= crate::domain::catalog::MAX_ENVIRONMENT_ENTRIES
                {
                    return Err(invalid("Environment entry limit exceeded"));
                }
                (
                    RevisionFence::Environment(environment.revision),
                    environment.value.name.clone(),
                    previous.is_some(),
                    previous.is_none_or(|row| row.enabled),
                )
            }
        };
        Ok(VariableAssignmentPlan {
            workspace: self.workspace_id(),
            destination,
            revision,
            name,
            value,
            target_name,
            replaces,
            enabled,
        })
    }

    pub async fn apply_variable_assignment(
        &mut self,
        plan: VariableAssignmentPlan,
    ) -> Result<(), StorageError> {
        if plan.workspace != self.workspace_id() {
            return Err(invalid("Variable assignment belongs to another workspace"));
        }
        match (plan.destination, plan.revision) {
            (VariableDestination::RequestDraft(id), RevisionFence::Request(expected)) => {
                let mut request = self.opened_request(id)?;
                if request.edit_revision != expected {
                    return Err(StorageError::Conflict);
                }
                if let Some(row) = request
                    .definition
                    .variables
                    .iter_mut()
                    .find(|row| row.key.trim() == plan.name)
                {
                    row.value = plan.value;
                } else {
                    request.definition.variables.push(InputRow {
                        enabled: true,
                        key: plan.name,
                        value: plan.value,
                    });
                }
                self.edit_request(id, expected, request.definition).await?;
            }
            (VariableDestination::Environment(id), RevisionFence::Environment(expected)) => {
                let projection = self.projection().await?;
                let environment = projection
                    .workspace
                    .environments
                    .into_iter()
                    .find(|env| env.value.id == id)
                    .ok_or(StorageError::NotFound)?;
                if environment.revision != expected {
                    return Err(StorageError::Conflict);
                }
                let mut entries = environment.value.entries;
                if let Some(row) = entries.iter_mut().find(|row| row.key.trim() == plan.name) {
                    row.value = plan.value;
                } else {
                    entries.push(EnvironmentEntry {
                        id: EnvironmentEntryId::new(),
                        enabled: true,
                        key: plan.name,
                        value: plan.value,
                    });
                }
                self.replace_environment_entries(id, expected, entries)
                    .await?;
            }
            _ => return Err(StorageError::InvalidDocument),
        }
        Ok(())
    }
}
