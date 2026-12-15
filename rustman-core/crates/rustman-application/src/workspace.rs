//! Coherent native workspace projection assembled only from authoritative record repositories.
use crate::{
    catalog::{Page, Versioned, WorkspaceCatalog},
    documents::StorageError,
    history::HistoryRepository,
    requests::{RecoveryDraft, RequestWorkspace, SavedRequest},
};
use rustman_domain::{
    catalog::{Collection, Environment, Member, Workspace, MAX_COLLECTION_DEPTH},
    history::HistoryEntry,
    CollectionId, RequestId, WorkspaceId,
};
use std::collections::HashSet;

const PAGE_SIZE: u16 = 64;
const MAX_PROJECTION_ENTITIES: usize = 10_000;

#[derive(Debug)]
pub struct WorkspaceProjection {
    pub workspace: Versioned<Workspace>,
    pub collections: Vec<Versioned<Collection>>,
    pub requests: Vec<WorkspaceRequest>,
    pub recovery_drafts: Vec<RecoveryDraft>,
    pub environments: Vec<Versioned<Environment>>,
    pub history: Vec<Versioned<HistoryEntry>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceRequest {
    pub collection_id: Option<CollectionId>,
    pub saved: SavedRequest,
}

#[derive(Clone)]
pub struct WorkspaceApplication {
    workspace_id: WorkspaceId,
    catalog: WorkspaceCatalog,
    requests: RequestWorkspace,
    history: HistoryRepository,
}

impl WorkspaceApplication {
    pub fn new(workspace_id: WorkspaceId, records: crate::records::RecordStoreHandle) -> Self {
        Self {
            workspace_id,
            catalog: WorkspaceCatalog::new(records.clone()),
            requests: RequestWorkspace::new(workspace_id, records.clone()),
            history: HistoryRepository::new(workspace_id, records),
        }
    }

    pub fn catalog(&self) -> &WorkspaceCatalog {
        &self.catalog
    }

    pub fn requests(&self) -> &RequestWorkspace {
        &self.requests
    }

    pub fn history(&self) -> &HistoryRepository {
        &self.history
    }

    pub async fn projection(&self) -> Result<WorkspaceProjection, StorageError> {
        self.project(true).await
    }

    /// Routine navigation excludes archived request bodies; browsing has its own paged port.
    pub async fn navigation_projection(&self) -> Result<WorkspaceProjection, StorageError> {
        self.project(false).await
    }

    async fn project(&self, include_history: bool) -> Result<WorkspaceProjection, StorageError> {
        let workspace = self.catalog.workspace(self.workspace_id).await?;
        let (collections, memberships) = self.collection_tree().await?;
        let saved = self.all_saved_requests().await?;
        let mut requests = Vec::with_capacity(saved.len());
        let mut seen_requests = HashSet::new();
        for saved in saved {
            let collection_id = memberships
                .iter()
                .find_map(|(request_id, collection_id)| {
                    (*request_id == saved.request_id).then_some(*collection_id)
                })
                .ok_or(StorageError::InvalidDocument)?;
            if !seen_requests.insert(saved.request_id) {
                return Err(StorageError::InvalidDocument);
            }
            requests.push(WorkspaceRequest {
                collection_id,
                saved,
            });
        }
        if memberships.len() != requests.len() {
            return Err(StorageError::InvalidDocument);
        }
        let recovery_drafts = self.all_recovery_drafts().await?;
        let environments = self.all_environments().await?;
        let history = if include_history { self.all_history().await? } else { Vec::new() };
        let entity_count = collections.len()
            + requests.len()
            + recovery_drafts.len()
            + environments.len()
            + history.len();
        if entity_count > MAX_PROJECTION_ENTITIES {
            return Err(StorageError::InvalidDocument);
        }
        // Detect edits crossing repository reads instead of returning a torn projection.
        if self.catalog.workspace(self.workspace_id).await?.revision != workspace.revision {
            return Err(StorageError::Conflict);
        }
        Ok(WorkspaceProjection {
            workspace,
            collections,
            requests,
            recovery_drafts,
            environments,
            history,
        })
    }

    async fn collection_tree(
        &self,
    ) -> Result<
        (
            Vec<Versioned<Collection>>,
            Vec<(RequestId, Option<CollectionId>)>,
        ),
        StorageError,
    > {
        let mut collections = Vec::new();
        let mut requests = Vec::new();
        let mut stack = vec![(None, 0_usize)];
        let mut seen_collections = HashSet::new();
        let mut seen_requests = HashSet::new();
        while let Some((parent, depth)) = stack.pop() {
            if depth > MAX_COLLECTION_DEPTH {
                return Err(StorageError::InvalidDocument);
            }
            for member in self.all_members(parent).await? {
                match member.value {
                    Member::Collection { id } => {
                        if !seen_collections.insert(id) {
                            return Err(StorageError::InvalidDocument);
                        }
                        let collection = self.catalog.collection(self.workspace_id, id).await?;
                        if collection.value.parent_id != parent {
                            return Err(StorageError::InvalidDocument);
                        }
                        collections.push(collection);
                        stack.push((Some(id), depth + 1));
                    }
                    Member::Request { id } => {
                        if !seen_requests.insert(id) {
                            return Err(StorageError::InvalidDocument);
                        }
                        requests.push((id, parent));
                    }
                }
            }
        }
        Ok((collections, requests))
    }

    async fn all_members(
        &self,
        parent: Option<CollectionId>,
    ) -> Result<Vec<Versioned<Member>>, StorageError> {
        let mut items = Vec::new();
        let mut after = None;
        loop {
            let Page { items: page, next } = self
                .catalog
                .list_children(self.workspace_id, parent, after, PAGE_SIZE)
                .await?;
            items.extend(page);
            let Some(next) = next else { break };
            after = Some(next);
        }
        Ok(items)
    }

    async fn all_saved_requests(&self) -> Result<Vec<SavedRequest>, StorageError> {
        let mut items = Vec::new();
        let mut after = None;
        loop {
            let page = self.requests.list_saved(after, PAGE_SIZE).await?;
            items.extend(page.items);
            let Some(next) = page.next else { break };
            after = Some(next);
        }
        Ok(items)
    }

    async fn all_recovery_drafts(&self) -> Result<Vec<RecoveryDraft>, StorageError> {
        let mut items = Vec::new();
        let mut after = None;
        loop {
            let page = self.requests.list_recovery(after, PAGE_SIZE).await?;
            items.extend(page.items);
            let Some(next) = page.next else { break };
            after = Some(next);
        }
        Ok(items)
    }

    async fn all_environments(&self) -> Result<Vec<Versioned<Environment>>, StorageError> {
        let mut items = Vec::new();
        let mut after = None;
        loop {
            let Page { items: page, next } = self
                .catalog
                .list_environments(self.workspace_id, after, PAGE_SIZE)
                .await?;
            items.extend(page);
            let Some(next) = next else { break };
            after = Some(next);
        }
        Ok(items)
    }

    async fn all_history(&self) -> Result<Vec<Versioned<HistoryEntry>>, StorageError> {
        let mut items = Vec::new();
        let mut after = None;
        loop {
            let Page { items: page, next } = self.history.list(after, PAGE_SIZE).await?;
            items.extend(page);
            if items.len() > MAX_PROJECTION_ENTITIES {
                return Err(StorageError::InvalidInput("History export exceeds 10000 entries".into()));
            }
            let Some(next) = next else { break };
            after = Some(parse_id(&next)?);
        }
        Ok(items)
    }
}

fn parse_id<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, StorageError> {
    serde_json::from_value(serde_json::Value::String(value.into()))
        .map_err(|_| StorageError::InvalidDocument)
}
