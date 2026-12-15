//! Explicit saved scope; ancestors carry structure, never implicit sibling requests.
use super::{invalid, ExchangePreview};
use crate::{documents::StorageError, workspace::WorkspaceProjection};
use rustman_domain::{CollectionId, EnvironmentId, RequestId};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub enum CollectionExportScope {
    All,
    Selected {
        collections: Vec<CollectionId>,
        requests: Vec<RequestId>,
        environments: Vec<EnvironmentId>,
    },
}

/// Frozen bytes from one coherent saved projection. Intentionally no Debug.
pub struct PreparedCollectionExport {
    pub preview: ExchangePreview,
    pub(crate) content: String,
}

impl PreparedCollectionExport {
    pub fn into_content(self) -> String {
        self.content
    }
}

impl CollectionExportScope {
    pub(crate) fn apply(&self, projection: &mut WorkspaceProjection) -> Result<(), StorageError> {
        let Self::Selected {
            collections,
            requests,
            environments,
        } = self
        else {
            return Ok(());
        };
        if collections.len() + requests.len() + environments.len() > 10_000 {
            return Err(invalid("Export selection exceeds the workspace limit"));
        }
        let mut selected: HashSet<_> = collections.iter().copied().collect();
        let requested: HashSet<_> = requests.iter().copied().collect();
        let envs: HashSet<_> = environments.iter().copied().collect();
        if selected.len() != collections.len()
            || requested.len() != requests.len()
            || envs.len() != environments.len()
        {
            return Err(invalid("Duplicate export selection"));
        }
        let parents: HashMap<_, _> = projection
            .collections
            .iter()
            .map(|c| (c.value.id, c.value.parent_id))
            .collect();
        let available_requests: HashSet<_> = projection
            .requests
            .iter()
            .map(|request| request.saved.request_id)
            .collect();
        let available_environments: HashSet<_> = projection
            .environments
            .iter()
            .map(|environment| environment.value.id)
            .collect();
        if selected.iter().any(|id| !parents.contains_key(id))
            || !requested.is_subset(&available_requests)
            || !envs.is_subset(&available_environments)
        {
            return Err(invalid(
                "Export selection changed or contains an unsaved item; select again",
            ));
        }
        // Expand descendants before adding structural ancestors, otherwise siblings leak.
        for _ in 0..rustman_domain::catalog::MAX_COLLECTION_DEPTH {
            let before = selected.len();
            for (id, parent) in &parents {
                if parent.is_some_and(|parent| selected.contains(&parent)) {
                    selected.insert(*id);
                }
            }
            if selected.len() == before {
                break;
            }
        }
        projection.requests.retain(|r| {
            requested.contains(&r.saved.request_id)
                || r.collection_id.is_some_and(|id| selected.contains(&id))
        });
        selected.extend(projection.requests.iter().filter_map(|r| r.collection_id));
        for start in selected.clone() {
            let mut current = Some(start);
            for _ in 0..=rustman_domain::catalog::MAX_COLLECTION_DEPTH {
                let Some(id) = current else {
                    break;
                };
                selected.insert(id);
                current = *parents.get(&id).ok_or(StorageError::InvalidDocument)?;
            }
            if current.is_some() {
                return Err(StorageError::InvalidDocument);
            }
        }
        projection
            .collections
            .retain(|c| selected.contains(&c.value.id));
        projection
            .environments
            .retain(|e| envs.contains(&e.value.id));
        Ok(())
    }
}
