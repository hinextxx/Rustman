use super::*;
use crate::environment::{DynamicValues, TemplateContext};
use rustman_domain::{
    catalog::{Environment, EnvironmentEntry},
    EnvironmentEntryId, EnvironmentId,
};

pub enum EnvironmentChange {
    Rename {
        name: String,
    },
    AddEntry {
        id: EnvironmentEntryId,
        key: String,
        value: String,
    },
    RenameEntry {
        id: EnvironmentEntryId,
        key: String,
    },
    SetValue {
        id: EnvironmentEntryId,
        value: String,
    },
    SetEnabled {
        id: EnvironmentEntryId,
        enabled: bool,
    },
    DeleteEntry {
        id: EnvironmentEntryId,
    },
    MoveEntry {
        id: EnvironmentEntryId,
        index: usize,
    },
    ReplaceEntries {
        entries: Vec<EnvironmentEntry>,
    },
}

pub(crate) fn environment_key(workspace: WorkspaceId, id: EnvironmentId) -> DocumentKey {
    key(format!("native-environment/{workspace}"), id)
}

impl WorkspaceCatalog {
    pub async fn environment(
        &self,
        workspace: WorkspaceId,
        id: EnvironmentId,
    ) -> Result<Versioned<Environment>, StorageError> {
        let value: Versioned<Environment> = self.required(&environment_key(workspace, id)).await?;
        if value.value.workspace_id != workspace
            || value.value.id != id
            || value.value.validate().is_err()
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(value)
    }

    pub async fn create_environment(
        &self,
        workspace: WorkspaceId,
        name: String,
    ) -> Result<Versioned<Environment>, StorageError> {
        validate_name(&name).map_err(invalid)?;
        let scope = self.workspace(workspace).await?;
        let environment = Environment {
            id: EnvironmentId::new(),
            workspace_id: workspace,
            name,
            entries: Vec::new(),
        };
        let revisions = self
            .store
            .commit(&[
                workspace_mutation(&scope)?,
                mutation(
                    environment_key(workspace, environment.id),
                    None,
                    &environment,
                )?,
            ])
            .await?;
        Ok(Versioned {
            revision: revision_at(&revisions, 1)?,
            value: environment,
        })
    }

    pub async fn change_environment(
        &self,
        workspace: WorkspaceId,
        id: EnvironmentId,
        expected: RecordRevision,
        change: EnvironmentChange,
    ) -> Result<Versioned<Environment>, StorageError> {
        let scope = self.workspace(workspace).await?;
        let mut environment = self.environment(workspace, id).await?;
        expect(environment.revision, expected)?;
        apply_change(&mut environment.value, change)?;
        environment.value.validate().map_err(invalid)?;
        let revisions = self
            .store
            .commit(&[
                workspace_mutation(&scope)?,
                mutation(
                    environment_key(workspace, id),
                    Some(expected),
                    &environment.value,
                )?,
            ])
            .await?;
        environment.revision = revision_at(&revisions, 1)?;
        Ok(environment)
    }

    pub async fn select_environment(
        &self,
        workspace: WorkspaceId,
        expected_workspace: RecordRevision,
        selected: Option<EnvironmentId>,
    ) -> Result<Versioned<Workspace>, StorageError> {
        let mut scope = self.workspace(workspace).await?;
        expect(scope.revision, expected_workspace)?;
        if let Some(id) = selected {
            self.environment(workspace, id).await?;
        }
        scope.value.selected_environment = selected;
        let revisions = self.store.commit(&[workspace_mutation(&scope)?]).await?;
        scope.revision = revision_at(&revisions, 0)?;
        Ok(scope)
    }

    pub async fn delete_environment(
        &self,
        workspace: WorkspaceId,
        id: EnvironmentId,
        expected: RecordRevision,
    ) -> Result<(), StorageError> {
        let mut scope = self.workspace(workspace).await?;
        let environment = self.environment(workspace, id).await?;
        expect(environment.revision, expected)?;
        if scope.value.selected_environment == Some(id) {
            scope.value.selected_environment = None;
        }
        self.store
            .commit(&[
                workspace_mutation(&scope)?,
                retired(environment_key(workspace, id), expected),
            ])
            .await?;
        Ok(())
    }

    pub async fn list_environments(
        &self,
        workspace: WorkspaceId,
        after: Option<String>,
        limit: u16,
    ) -> Result<Page<Environment>, StorageError> {
        self.workspace(workspace).await?;
        self.page(
            format!("native-environment/{workspace}"),
            after,
            limit,
            |key, environment: &Environment| {
                key == environment.id.to_string()
                    && environment.workspace_id == workspace
                    && environment.validate().is_ok()
            },
        )
        .await
    }

    pub async fn capture_environment(
        &self,
        workspace: WorkspaceId,
        dynamic: DynamicValues,
    ) -> Result<TemplateContext, StorageError> {
        let scope = self.workspace(workspace).await?;
        let Some(id) = scope.value.selected_environment else {
            return Ok(TemplateContext::capture([], dynamic));
        };
        let environment = self.environment(workspace, id).await?;
        // Every environment edit changes the workspace fence; never combine two committed snapshots.
        expect(self.workspace(workspace).await?.revision, scope.revision)?;
        Ok(TemplateContext::capture(
            environment
                .value
                .entries
                .iter()
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
            dynamic,
        ))
    }
}

fn apply_change(
    environment: &mut Environment,
    change: EnvironmentChange,
) -> Result<(), StorageError> {
    match change {
        EnvironmentChange::Rename { name } => environment.name = name,
        EnvironmentChange::AddEntry { id, key, value } => {
            environment.entries.push(EnvironmentEntry {
                id,
                key,
                value,
                enabled: true,
            })
        }
        EnvironmentChange::RenameEntry { id, key } => entry(environment, id)?.key = key,
        EnvironmentChange::SetValue { id, value } => entry(environment, id)?.value = value,
        EnvironmentChange::SetEnabled { id, enabled } => entry(environment, id)?.enabled = enabled,
        EnvironmentChange::DeleteEntry { id } => {
            entry(environment, id)?;
            environment.entries.retain(|entry| entry.id != id);
        }
        EnvironmentChange::MoveEntry { id, index } => {
            if index >= environment.entries.len() {
                return Err(invalid("Environment entry position is out of bounds"));
            }
            let current = environment
                .entries
                .iter()
                .position(|entry| entry.id == id)
                .ok_or(StorageError::NotFound)?;
            let entry = environment.entries.remove(current);
            environment.entries.insert(index, entry);
        }
        EnvironmentChange::ReplaceEntries { entries } => environment.entries = entries,
    }
    Ok(())
}
fn entry(
    environment: &mut Environment,
    id: EnvironmentEntryId,
) -> Result<&mut EnvironmentEntry, StorageError> {
    environment
        .entries
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or(StorageError::NotFound)
}
