use super::DesktopWorkspace;
use crate::{
    documents::StorageError,
    domain::{CollectionId, catalog::{Collection, Member, MAX_COLLECTION_DEPTH}, request::ProtocolDefinition},
    environment::DynamicValues,
    http_defaults::{DefaultsSources, HttpDefaultsMovePreview},
    records::RecordRevision,
};
use std::collections::HashSet;

fn descendant(mut parent: Option<CollectionId>, root: CollectionId, collections: &[Collection]) -> bool {
    for _ in 0..=MAX_COLLECTION_DEPTH {
        let Some(id) = parent else { return false; };
        if id == root { return true; }
        parent = collections.iter().find(|c| c.id == id).and_then(|c| c.parent_id);
    }
    false
}

fn summary(result: Result<DefaultsSources, StorageError>, collections: &[Collection]) -> String {
    let name = |id: CollectionId| collections.iter().find(|c| c.id == id).map(|c| c.name.as_str()).unwrap_or("missing collection");
    match result {
        Err(error) => format!("Unavailable: {error}"),
        Ok(source) => {
            let inherited = source.headers.iter().filter_map(|(header, owner)| owner.map(|id| format!("{header} from {}", name(id)))).take(12).collect::<Vec<_>>();
            format!("Header sources: {}{}; authentication: {}", if inherited.is_empty() { "request / none".into() } else { inherited.join(", ") },
                if source.headers.values().filter(|owner| owner.is_some()).count() > 12 { " (first 12)" } else { "" },
                source.authentication.map(name).unwrap_or("request / none"))
        }
    }
}

impl DesktopWorkspace {
    pub async fn preview_http_defaults_move(&self, item: Member, expected_parent: Option<CollectionId>, destination: Option<CollectionId>, dynamic: DynamicValues) -> Result<HttpDefaultsMovePreview, StorageError> {
        let projection = self.application.projection().await?;
        let defaults = self.http_defaults().load().await?.configuration;
        defaults.validate_owners(&projection)?;
        let environment = self.capture_environment(dynamic).await?;
        let before = projection.collections.iter().map(|c| c.value.clone()).collect::<Vec<_>>();
        if destination.is_some_and(|id| !before.iter().any(|c| c.id == id)) { return Err(StorageError::NotFound); }
        let previous = match item {
            Member::Collection { id } => before.iter().find(|c| c.id == id).ok_or(StorageError::NotFound)?.parent_id,
            Member::Request { id } => projection.requests.iter().find(|r| r.saved.request_id == id).ok_or(StorageError::NotFound)?.collection_id,
        };
        if previous != expected_parent { return Err(StorageError::Conflict); }
        let mut after = before.clone();
        if let Member::Collection { id } = item {
            after.iter_mut().find(|c| c.id == id).ok_or(StorageError::NotFound)?.parent_id = destination;
            for collection in &after {
                let mut cursor = Some(collection.id);
                let mut visited = HashSet::new();
                while let Some(id) = cursor {
                    if !visited.insert(id) || visited.len() > MAX_COLLECTION_DEPTH { return Err(StorageError::InvalidInput("Move would create a cycle or exceed collection depth".into())); }
                    cursor = after.iter().find(|c| c.id == id).ok_or(StorageError::NotFound)?.parent_id;
                }
            }
        }
        let mut preview = HttpDefaultsMovePreview { workspace_revision: projection.workspace.revision, affected_http_requests: 0, descriptions: Vec::new() };
        for request in &projection.requests {
            let affected = match item {
                Member::Collection { id } => descendant(request.collection_id, id, &before),
                Member::Request { id } => request.saved.request_id == id,
            };
            let ProtocolDefinition::Http(http) = &request.saved.definition.protocol else { continue; };
            if !affected { continue; }
            preview.affected_http_requests += 1;
            if preview.descriptions.len() == 32 { continue; }
            let context = environment.clone().with_precedence(request.saved.definition.variables.iter().filter(|r| r.enabled).map(|r| (r.key.as_str(), r.value.as_str())));
            let parent = if matches!(item, Member::Request { .. }) { destination } else { request.collection_id };
            let old = defaults.resolve(request.saved.request_id, request.collection_id, &before, http, &context).map(|r| r.sources);
            let new = defaults.resolve(request.saved.request_id, parent, &after, http, &context).map(|r| r.sources);
            preview.descriptions.push(format!("{}\nBefore: {}\nAfter: {}", request.saved.definition.name, summary(old, &before), summary(new, &after)));
        }
        if self.application.catalog().workspace(self.workspace_id).await?.revision != preview.workspace_revision { return Err(StorageError::Conflict); }
        Ok(preview)
    }

    pub async fn move_saved_item_reviewed(&self, item: Member, expected_parent: Option<CollectionId>, destination: Option<CollectionId>, revision: RecordRevision) -> Result<(), StorageError> {
        self.application.catalog().relocate_saved_item_reviewed(self.workspace_id, item, expected_parent, destination, Some(revision)).await
    }
}
