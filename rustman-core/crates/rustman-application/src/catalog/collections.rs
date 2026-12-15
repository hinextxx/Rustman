use super::*;
use rustman_domain::{
    catalog::{Collection, Member, MAX_COLLECTION_DEPTH},
    CollectionId,
};
use std::collections::HashSet;

pub(crate) fn collection_key(workspace: WorkspaceId, id: CollectionId) -> DocumentKey {
    key(format!("native-collection/{workspace}"), id)
}
pub(super) fn member_namespace(workspace: WorkspaceId, parent: Option<CollectionId>) -> String {
    format!(
        "native-members/{workspace}/{}",
        parent.map_or_else(|| "root".into(), |id| id.to_string())
    )
}
pub(crate) fn member_key(
    workspace: WorkspaceId,
    parent: Option<CollectionId>,
    member: &Member,
) -> DocumentKey {
    key(member_namespace(workspace, parent), member.key())
}

impl WorkspaceCatalog {
    pub async fn collection(
        &self,
        workspace: WorkspaceId,
        id: CollectionId,
    ) -> Result<Versioned<Collection>, StorageError> {
        let value: Versioned<Collection> = self.required(&collection_key(workspace, id)).await?;
        if value.value.id != id
            || value.value.workspace_id != workspace
            || validate_name(&value.value.name).is_err()
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(value)
    }

    pub async fn create_collection(
        &self,
        workspace: WorkspaceId,
        parent: Option<CollectionId>,
        name: String,
    ) -> Result<Versioned<Collection>, StorageError> {
        self.create_collection_copy(workspace, parent, name, None).await
    }

    pub(crate) async fn create_collection_copy(
        &self, workspace: WorkspaceId, parent: Option<CollectionId>, name: String, source: Option<CollectionId>,
    ) -> Result<Versioned<Collection>, StorageError> {
        validate_name(&name).map_err(invalid)?;
        let scope = self.workspace(workspace).await?;
        self.validate_parent(workspace, parent, None).await?;
        let collection = Collection {
            id: CollectionId::new(),
            workspace_id: workspace,
            parent_id: parent,
            name,
        };
        let member = Member::Collection { id: collection.id };
        let mut plan = vec![
                workspace_mutation(&scope)?,
                mutation(collection_key(workspace, collection.id), None, &collection)?,
                mutation(member_key(workspace, parent, &member), None, &member)?,
            ];
        if let Some(source) = source {
            self.collection(workspace, source).await?;
            if let Some(notes) = crate::notes::CollectionNotesRepository::new(workspace, self.store.clone()).copy_mutation(source, collection.id).await? {
                plan.push(notes);
            }
            let repository = crate::http_defaults::HttpDefaultsRepository::new(workspace, self.store.clone());
            let mut defaults = repository.load().await?;
            if let Some(config) = defaults.configuration.collections.get(&source).cloned() {
                defaults.configuration.collections.insert(collection.id, config);
                plan.push(repository.mutation(&defaults)?);
            }
        }
        let revisions = self.store.commit(&plan).await?;
        Ok(Versioned {
            revision: revision_at(&revisions, 1)?,
            value: collection,
        })
    }

    pub async fn rename_collection(
        &self,
        workspace: WorkspaceId,
        id: CollectionId,
        expected: RecordRevision,
        name: String,
    ) -> Result<Versioned<Collection>, StorageError> {
        validate_name(&name).map_err(invalid)?;
        let scope = self.workspace(workspace).await?;
        let mut collection = self.collection(workspace, id).await?;
        expect(collection.revision, expected)?;
        collection.value.name = name;
        let versions = self
            .store
            .commit(&[
                workspace_mutation(&scope)?,
                mutation(
                    collection_key(workspace, id),
                    Some(expected),
                    &collection.value,
                )?,
            ])
            .await?;
        collection.revision = revision_at(&versions, 1)?;
        Ok(collection)
    }

    /// Leaf moves are bounded; non-empty subtree moves require a separate planned traversal.
    pub async fn move_collection(
        &self,
        workspace: WorkspaceId,
        id: CollectionId,
        expected: RecordRevision,
        parent: Option<CollectionId>,
    ) -> Result<Versioned<Collection>, StorageError> {
        let scope = self.workspace(workspace).await?;
        let mut collection = self.collection(workspace, id).await?;
        expect(collection.revision, expected)?;
        self.validate_parent(workspace, parent, Some(id)).await?;
        if parent == collection.value.parent_id {
            return Ok(collection);
        }
        self.ensure_empty(workspace, id).await?;
        let member = Member::Collection { id };
        let old_key = member_key(workspace, collection.value.parent_id, &member);
        let old = self.checked_member(&old_key, &member).await?;
        let new_key = member_key(workspace, parent, &member);
        let new_revision = self.vacant_revision(&new_key).await?;
        collection.value.parent_id = parent;
        let revisions = self
            .store
            .commit(&[
                workspace_mutation(&scope)?,
                mutation(
                    collection_key(workspace, id),
                    Some(expected),
                    &collection.value,
                )?,
                retired(old_key, old),
                mutation(new_key, new_revision, &member)?,
            ])
            .await?;
        collection.revision = revision_at(&revisions, 1)?;
        Ok(collection)
    }

    pub async fn delete_collection(
        &self,
        workspace: WorkspaceId,
        id: CollectionId,
        expected: RecordRevision,
    ) -> Result<(), StorageError> {
        let scope = self.workspace(workspace).await?;
        let collection = self.collection(workspace, id).await?;
        expect(collection.revision, expected)?;
        self.ensure_empty(workspace, id).await?;
        let member = Member::Collection { id };
        let membership = member_key(workspace, collection.value.parent_id, &member);
        let revision = self.checked_member(&membership, &member).await?;
        let mut plan = vec![
                workspace_mutation(&scope)?,
                retired(collection_key(workspace, id), expected),
                retired(membership, revision),
            ];
        if let Some(notes) = crate::notes::CollectionNotesRepository::new(workspace, self.store.clone()).removal(id).await? {
            plan.push(notes);
        }
        if let Some(defaults) = crate::http_defaults::HttpDefaultsRepository::new(workspace, self.store.clone()).removal(member).await? {
            plan.push(defaults);
        }
        self.store.commit(&plan).await?;
        Ok(())
    }

    pub async fn list_children(
        &self,
        workspace: WorkspaceId,
        parent: Option<CollectionId>,
        after: Option<String>,
        limit: u16,
    ) -> Result<Page<Member>, StorageError> {
        self.workspace(workspace).await?;
        if let Some(parent) = parent {
            self.collection(workspace, parent).await?;
        }
        self.page(
            member_namespace(workspace, parent),
            after,
            limit,
            |key, member: &Member| key == member.key(),
        )
        .await
    }

    async fn ensure_empty(
        &self,
        workspace: WorkspaceId,
        id: CollectionId,
    ) -> Result<(), StorageError> {
        if !self
            .list_children(workspace, Some(id), None, 1)
            .await?
            .items
            .is_empty()
        {
            return Err(invalid("Collection must be empty for deletion or movement"));
        }
        Ok(())
    }

    async fn validate_parent(
        &self,
        workspace: WorkspaceId,
        mut parent: Option<CollectionId>,
        moving: Option<CollectionId>,
    ) -> Result<(), StorageError> {
        let mut visited = HashSet::new();
        while let Some(id) = parent {
            if moving == Some(id) {
                return Err(invalid("Collection movement would create a cycle"));
            }
            if !visited.insert(id) {
                return Err(StorageError::InvalidDocument);
            }
            if visited.len() >= MAX_COLLECTION_DEPTH {
                return Err(invalid("Collection depth limit exceeded"));
            }
            parent = self.collection(workspace, id).await?.value.parent_id;
        }
        Ok(())
    }

    pub(super) async fn checked_member(
        &self,
        key: &DocumentKey,
        member: &Member,
    ) -> Result<RecordRevision, StorageError> {
        let current: Versioned<Member> = self.required(key).await.map_err(|error| {
            if error == StorageError::NotFound {
                StorageError::InvalidDocument
            } else {
                error
            }
        })?;
        if current.value != *member {
            return Err(StorageError::InvalidDocument);
        }
        Ok(current.revision)
    }

    pub(super) async fn vacant_revision(
        &self,
        key: &DocumentKey,
    ) -> Result<Option<RecordRevision>, StorageError> {
        let current = self.raw(key).await?;
        if current.as_ref().is_some_and(|r| r.value.is_some()) {
            return Err(StorageError::InvalidDocument);
        }
        Ok(current.map(|r| r.revision))
    }
}
