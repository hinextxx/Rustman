//! Structural moves never save editor drafts or rewrite descendant definitions.
use super::*;
use crate::{runner::profiles::RunProfileRepository, workspace::WorkspaceApplication};
use rustman_domain::{
    CollectionId,
    catalog::{MAX_COLLECTION_DEPTH, Member},
};
use std::collections::{HashMap, HashSet};

impl WorkspaceCatalog {
    pub async fn relocate_saved_item(
        &self,
        workspace: WorkspaceId,
        item: Member,
        expected_parent: Option<CollectionId>,
        destination: Option<CollectionId>,
    ) -> Result<(), StorageError> {
        self.relocate_saved_item_reviewed(workspace, item, expected_parent, destination, None).await
    }

    pub(crate) async fn relocate_saved_item_reviewed(
        &self, workspace: WorkspaceId, item: Member, expected_parent: Option<CollectionId>,
        destination: Option<CollectionId>, reviewed_revision: Option<RecordRevision>,
    ) -> Result<(), StorageError> {
        let mut projection = WorkspaceApplication::new(workspace, self.store.clone())
            .projection()
            .await?;
        if reviewed_revision.is_some_and(|revision| revision != projection.workspace.revision) {
            return Err(invalid("Workspace changed after Move preview; review the destination again"));
        }
        if destination.is_some_and(|id| !projection.collections.iter().any(|c| c.value.id == id)) {
            return Err(invalid("Destination collection no longer exists"));
        }
        let previous = match item {
            Member::Collection { id } => {
                projection
                    .collections
                    .iter()
                    .find(|c| c.value.id == id)
                    .ok_or(StorageError::NotFound)?
                    .value
                    .parent_id
            }
            Member::Request { id } => {
                projection
                    .requests
                    .iter()
                    .find(|r| r.saved.request_id == id)
                    .ok_or_else(|| invalid("Save the request before moving it"))?
                    .collection_id
            }
        };
        if previous != expected_parent {
            return Err(invalid(
                "Item location changed; reopen Move to before retrying",
            ));
        }
        if previous == destination {
            return Ok(());
        }

        let mut plan = match item {
            Member::Request { id } => {
                let mut plan = self
                    .request_save_plan(workspace, id, Some(destination))
                    .await?;
                // Keep the earlier projection fence, not a revision read after validation.
                plan[0] = workspace_mutation(&projection.workspace)?;
                projection
                    .requests
                    .iter_mut()
                    .find(|r| r.saved.request_id == id)
                    .ok_or(StorageError::NotFound)?
                    .collection_id = destination;
                plan
            }
            Member::Collection { id } => {
                let collection = projection
                    .collections
                    .iter_mut()
                    .find(|c| c.value.id == id)
                    .ok_or(StorageError::NotFound)?;
                let old_key = member_key(workspace, previous, &item);
                let old_revision = self.checked_member(&old_key, &item).await?;
                let new_key = member_key(workspace, destination, &item);
                let new_revision = self.vacant_revision(&new_key).await?;
                collection.value.parent_id = destination;
                vec![
                    workspace_mutation(&projection.workspace)?,
                    mutation(
                        collection_key(workspace, id),
                        Some(collection.revision),
                        &collection.value,
                    )?,
                    retired(old_key, old_revision),
                    mutation(new_key, new_revision, &item)?,
                ]
            }
        };

        let parents: HashMap<_, _> = projection
            .collections
            .iter()
            .map(|c| (c.value.id, c.value.parent_id))
            .collect();
        for id in parents.keys() {
            let mut visited = HashSet::new();
            let mut cursor = Some(*id);
            while let Some(id) = cursor {
                if !visited.insert(id) {
                    return Err(invalid("Collection movement would create a cycle"));
                }
                if visited.len() > MAX_COLLECTION_DEPTH {
                    return Err(invalid("Moved subtree exceeds the collection depth limit"));
                }
                cursor = *parents.get(&id).ok_or(StorageError::InvalidDocument)?;
            }
        }

        // Profiles are independent records. Fence their unchanged value in the same
        // transaction so a move cannot silently invalidate a saved workflow scope.
        let profile_key = key("native-run-profiles", workspace);
        let profile_record = self.raw(&profile_key).await?;
        let profiles = RunProfileRepository::new(workspace, self.store.clone())
            .list()
            .await?;
        if profiles.revision != profile_record.as_ref().map(|r| r.revision) {
            return Err(StorageError::Conflict);
        }
        for profile in profiles.profiles {
            for id in profile.request_ids {
                let mut cursor = projection
                    .requests
                    .iter()
                    .find(|r| r.saved.request_id == id)
                    .ok_or(StorageError::InvalidDocument)?
                    .collection_id;
                let mut in_scope = false;
                while let Some(id) = cursor {
                    if id == profile.collection {
                        in_scope = true;
                        break;
                    }
                    cursor = *parents.get(&id).ok_or(StorageError::InvalidDocument)?;
                }
                if !in_scope {
                    return Err(invalid(
                        "Move would invalidate a saved collection run profile; update that profile first",
                    ));
                }
            }
        }
        plan.push(RecordMutation {
            key: profile_key,
            expected_revision: profile_record.as_ref().map(|r| r.revision),
            value: profile_record.and_then(|r| r.value),
        });
        let revisions = self.store.commit(&plan).await?;
        if revisions.len() != plan.len() {
            return Err(StorageError::Protocol(
                "Move acknowledgment is uncertain; reload the catalog before retrying".into(),
            ));
        }
        Ok(())
    }
}
