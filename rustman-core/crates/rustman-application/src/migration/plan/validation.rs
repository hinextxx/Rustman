use super::*;
use crate::documents::StorageError;
use rustman_domain::catalog::validate_name;
use std::collections::{HashMap, HashSet};

impl ConversionPlan {
    pub fn validate(&self, manifest: &InventoryManifest) -> Result<(), StorageError> {
        manifest.validate()?;
        if self.version != PLAN_VERSION
            || self.migration_id != manifest.id
            || self.provenance != manifest.sources
            || self.workspace_id != manifest.project.workspace_id
            || self.selected_environment != manifest.project.selected_environment
            || self.diagnostics.project != manifest.project.issues
            || self.diagnostics.supplemental != manifest.supplements.issues
            || self.diagnostics.blocker_count
                != manifest.project.blocker_count + manifest.supplements.blocker_count
            || self.diagnostics.omitted_issues
                != manifest.project.omitted_issues + manifest.supplements.omitted_issues
            || self
                .diagnostics
                .resolution
                .as_ref()
                .is_some_and(|resolution| resolution.validate(manifest).is_err())
            || validate_name(&self.workspace_name).is_err()
        {
            return Err(StorageError::InvalidDocument);
        }
        if self.collections.len() != manifest.project.collections.len()
            || self.environments.len() != manifest.project.environments.len()
            || self.history.len() != manifest.supplements.history.len()
            || self.legacy_metadata.collections.len() != self.collections.len()
            || self.legacy_metadata.environment_paths.len() != self.environments.len()
        {
            return Err(StorageError::InvalidDocument);
        }
        if self
            .legacy_metadata
            .collections
            .iter()
            .enumerate()
            .any(|(index, item)| item.source_index != index)
            || self
                .legacy_metadata
                .environment_paths
                .iter()
                .enumerate()
                .any(|(index, item)| item.source_index != index)
        {
            return Err(StorageError::InvalidDocument);
        }
        let mut identities = HashSet::from([self.workspace_id.to_string()]);
        let collection_ids: HashSet<_> = self.collections.iter().map(|c| c.collection.id).collect();
        for (index, (planned, mapped)) in self
            .collections
            .iter()
            .zip(&manifest.project.collections)
            .enumerate()
        {
            if planned.source_index != index
                || planned.collection.id != mapped.id
                || planned.collection.workspace_id != self.workspace_id
                || planned.collection.parent_id.is_some()
                || validate_name(&planned.collection.name).is_err()
                || !identities.insert(planned.collection.id.to_string())
            {
                return Err(StorageError::InvalidDocument);
            }
        }
        for (planned, mapped) in self.environments.iter().zip(&manifest.project.environments) {
            if planned.id != mapped.id
                || planned.workspace_id != self.workspace_id
                || planned.validate().is_err()
                || planned.entries.iter().map(|e| e.id).collect::<Vec<_>>() != mapped.entries
                || !identities.insert(planned.id.to_string())
                || planned
                    .entries
                    .iter()
                    .any(|e| !identities.insert(e.id.to_string()))
            {
                return Err(StorageError::InvalidDocument);
            }
        }
        let expected_requests: HashMap<_, _> = manifest
            .project
            .collections
            .iter()
            .enumerate()
            .flat_map(|(c, collection)| {
                collection
                    .requests
                    .iter()
                    .enumerate()
                    .map(move |(r, id)| (*id, (c, r, collection.id)))
            })
            .collect();
        if self.saved_requests.len() != expected_requests.len() {
            return Err(StorageError::InvalidDocument);
        }
        for request in &self.saved_requests {
            let Some(&(collection, index, collection_id)) = expected_requests.get(&request.id)
            else {
                return Err(StorageError::InvalidDocument);
            };
            if request.source_collection != collection
                || request.source_index != index
                || request.collection_id != collection_id
                || !collection_ids.contains(&request.collection_id)
                || !identities.insert(request.id.to_string())
                || request
                    .definition
                    .as_ref()
                    .is_some_and(|d| d.validate_for_save().is_err())
                || request.definition.is_some()
                    && (!request.unresolved_variables.is_empty()
                        || !request.unresolved_websocket_protocols.is_empty())
            {
                return Err(StorageError::InvalidDocument);
            }
        }
        let expected_drafts: HashMap<_, _> = manifest
            .supplements
            .drafts
            .iter()
            .enumerate()
            .map(|(index, m)| (m.request_id, (m.draft_id, index, DraftOrigin::Rest)))
            .chain(
                manifest
                    .supplements
                    .graphql
                    .iter()
                    .enumerate()
                    .map(|(index, m)| (m.request_id, (m.draft_id, index, DraftOrigin::Graphql))),
            )
            .chain(
                manifest
                    .supplements
                    .realtime
                    .iter()
                    .enumerate()
                    .map(|(index, m)| {
                        (
                            m.request_id,
                            (
                                m.draft_id,
                                index,
                                match index {
                                    0 => DraftOrigin::Sse,
                                    1 => DraftOrigin::SocketIo,
                                    _ => DraftOrigin::Mqtt,
                                },
                            ),
                        )
                    }),
            )
            .collect();
        if self.recovery_drafts.len() != expected_drafts.len() {
            return Err(StorageError::InvalidDocument);
        }
        for draft in &self.recovery_drafts {
            if expected_drafts.get(&draft.request_id)
                != Some(&(draft.draft_id, draft.source_index, draft.origin))
                || !identities.insert(draft.request_id.to_string())
                || !identities.insert(draft.draft_id.to_string())
                || draft
                    .definition
                    .as_ref()
                    .is_some_and(|d| d.validate_for_save().is_err())
                || draft.definition.is_some()
                    && (!draft.unresolved_variables.is_empty()
                        || !draft.unresolved_websocket_protocols.is_empty())
            {
                return Err(StorageError::InvalidDocument);
            }
        }
        for (entry, id) in self.history.iter().zip(&manifest.supplements.history) {
            if entry.id != *id
                || entry.workspace_id != self.workspace_id
                || entry.validate().is_err()
                || !identities.insert(entry.id.to_string())
            {
                return Err(StorageError::InvalidDocument);
            }
        }
        let requests: HashSet<_> = self
            .saved_requests
            .iter()
            .map(|r| r.id)
            .chain(self.recovery_drafts.iter().map(|r| r.request_id))
            .collect();
        if self
            .layout
            .rest_open_requests
            .iter()
            .flatten()
            .any(|id| !requests.contains(id))
            || self
                .layout
                .rest_active_request
                .is_some_and(|id| !requests.contains(&id))
            || self.layout.session.as_ref().is_some_and(|s| {
                s.graphql_active_request
                    .is_some_and(|id| !requests.contains(&id))
                    || s.opaque_host_state.is_empty()
                    || s.opaque_host_state.len() > 1024 * 1024
            })
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }
}
