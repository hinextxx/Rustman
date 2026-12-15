//! Bounded catalog transactions. Preparation never writes or changes open editors.
use super::*;
use crate::{
    catalog::{
        RequestLocation, collection_key, key, location_key, member_key, mutation, retired,
        workspace_mutation,
    },
    desktop::desktop_mutation,
    documents::DocumentKey,
    domain::{DraftId, catalog::MAX_COLLECTION_DEPTH, request::ProtocolDefinition},
    records::RecordMutation,
    requests::attach_authoring,
};
use std::collections::HashSet;

const MAX_MUTATIONS: usize = 1_024;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct CatalogDeleteSummary {
    pub name: String,
    pub collections: Vec<CollectionId>,
    pub requests: Vec<RequestId>,
    pub unsaved_requests: usize,
    pub recovery_drafts: usize,
}

pub struct CatalogDeletePlan {
    workspace: WorkspaceId,
    summary: CatalogDeleteSummary,
    mutations: Vec<RecordMutation>,
    desktop: DesktopState,
    desktop_index: usize,
    editors: Vec<(RequestId, DraftId, Revision, Option<RecordRevision>)>,
}

impl CatalogDeletePlan {
    pub fn summary(&self) -> &CatalogDeleteSummary {
        &self.summary
    }
}

impl DesktopWorkspace {
    pub async fn duplicate_collection_tree(
        &self,
        source: CollectionId,
        parent: Option<CollectionId>,
    ) -> Result<DuplicatedCollection, StorageError> {
        let projection = self.application.navigation_projection().await?;
        let sources = subtree(&projection, source)?;
        let mut parent_depth = 0;
        let mut cursor = parent;
        while let Some(id) = cursor {
            parent_depth += 1;
            if parent_depth >= MAX_COLLECTION_DEPTH {
                return Err(invalid("Collection depth limit exceeded"));
            }
            cursor = projection
                .collections
                .iter()
                .find(|c| c.value.id == id)
                .ok_or(StorageError::NotFound)?
                .value
                .parent_id;
        }
        let requests = projection
            .requests
            .iter()
            .filter(|r| r.collection_id.is_some_and(|id| sources.contains(&id)))
            .collect::<Vec<_>>();
        if projection.collections.len() + projection.requests.len() + sources.len() + requests.len()
            > 10_000
        {
            return Err(invalid(
                "Collection copy exceeds the workspace entity limit",
            ));
        }
        let mapping = sources
            .iter()
            .map(|id| (*id, CollectionId::new()))
            .collect::<HashMap<_, _>>();
        let mut plan = vec![workspace_mutation(&projection.workspace)?];
        let mut defaults = self.http_defaults().load().await?;
        defaults.configuration.validate_owners(&projection)?;
        for id in &sources {
            let original = &projection
                .collections
                .iter()
                .find(|c| c.value.id == *id)
                .ok_or(StorageError::InvalidDocument)?
                .value;
            let mut depth = parent_depth + 1;
            let mut cursor = original.id;
            while cursor != source {
                depth += 1;
                cursor = projection
                    .collections
                    .iter()
                    .find(|c| c.value.id == cursor)
                    .and_then(|c| c.value.parent_id)
                    .ok_or(StorageError::InvalidDocument)?;
            }
            if depth > MAX_COLLECTION_DEPTH {
                return Err(invalid("Collection depth limit exceeded"));
            }
            let collection = Collection {
                id: mapping[id],
                workspace_id: self.workspace_id,
                parent_id: if *id == source {
                    parent
                } else {
                    original.parent_id.and_then(|id| mapping.get(&id).copied())
                },
                name: if *id == source {
                    copy_name(&original.name)
                } else {
                    original.name.clone()
                },
            };
            let member = Member::Collection { id: collection.id };
            plan.push(mutation(
                collection_key(self.workspace_id, collection.id),
                None,
                &collection,
            )?);
            plan.push(mutation(
                member_key(self.workspace_id, collection.parent_id, &member),
                None,
                &member,
            )?);
            if let Some(notes) = self.collection_notes().copy_mutation(*id, collection.id).await? {
                plan.push(notes);
            }
            if let Some(config) = defaults.configuration.collections.get(id).cloned() {
                defaults
                    .configuration
                    .collections
                    .insert(collection.id, config);
            }
        }
        let mut request_ids = Vec::new();
        for request in requests {
            let source_id = request.saved.request_id;
            let id = RequestId::new();
            let parent = request
                .collection_id
                .and_then(|id| mapping.get(&id).copied());
            let repository = self.application.requests();
            let mut definition =
                repository.imported_definition_mutation(id, &request.saved.definition)?;
            attach_authoring(
                &mut definition,
                repository.saved_authoring(source_id).await?,
            )?;
            plan.push(definition);
            let member = Member::Request { id };
            plan.push(mutation(
                member_key(self.workspace_id, parent, &member),
                None,
                &member,
            )?);
            plan.push(mutation(
                location_key(self.workspace_id, id),
                None,
                &RequestLocation {
                    workspace_id: self.workspace_id,
                    request_id: id,
                    collection_id: parent,
                },
            )?);
            if let Some(config) = defaults.configuration.requests.get(&source_id).cloned() {
                defaults.configuration.requests.insert(id, config);
            }
            let example = match request.saved.definition.protocol {
                ProtocolDefinition::Http(_) => {
                    self.payload_examples().copy_mutation(source_id, id).await?
                }
                ProtocolDefinition::Graphql(_) | ProtocolDefinition::Grpc(_) => {
                    self.operation_examples()
                        .copy_mutation(source_id, id)
                        .await?
                }
                _ => None,
            };
            plan.extend(example);
            request_ids.push(id);
            validate_plan(&plan)?;
        }
        plan.push(self.http_defaults().mutation(&defaults)?);
        validate_plan(&plan)?;
        let revisions = self.records.commit(&plan).await?;
        check_ack(&plan, &revisions)?;
        Ok(DuplicatedCollection {
            root_id: mapping[&source],
            request_ids,
        })
    }

    pub async fn prepare_catalog_delete(
        &self,
        item: Member,
    ) -> Result<CatalogDeletePlan, StorageError> {
        let projection = self.application.navigation_projection().await?;
        let (collections, requests, name) = match item {
            Member::Collection { id } => {
                let ids = subtree(&projection, id)?;
                let requests = projection
                    .requests
                    .iter()
                    .filter(|r| r.collection_id.is_some_and(|id| ids.contains(&id)))
                    .map(|r| r.saved.request_id)
                    .collect::<Vec<_>>();
                let name = projection
                    .collections
                    .iter()
                    .find(|c| c.value.id == id)
                    .ok_or(StorageError::NotFound)?
                    .value
                    .name
                    .clone();
                (ids, requests, name)
            }
            Member::Request { id } => {
                let name = self
                    .editors
                    .get(&id)
                    .map(|e| e.capture().definition().name.clone())
                    .or_else(|| {
                        projection
                            .requests
                            .iter()
                            .find(|r| r.saved.request_id == id)
                            .map(|r| r.saved.definition.name.clone())
                    })
                    .ok_or(StorageError::NotFound)?;
                (Vec::new(), vec![id], name)
            }
        };
        // Runner references are user-authored configuration, not disposable cache.
        // Require explicit retarget/removal instead of silently deleting profiles.
        let profiles = self.run_profiles().await?;
        let scenarios = crate::runner::scenario::profiles::ScenarioRepository::new(
            self.workspace_id,
            self.records.clone(),
        )
        .list()
        .await?;
        if profiles.profiles.iter().any(|p| {
            collections.contains(&p.collection)
                || p.request_ids.iter().any(|id| requests.contains(id))
        }) || scenarios.profiles.iter().any(|p| {
            collections.contains(&p.collection)
                || p.steps
                    .iter()
                    .filter_map(|s| s.saved_request())
                    .any(|id| requests.contains(&id))
        }) {
            return Err(invalid(
                "Saved runner profiles or scenarios reference these items. Retarget or remove those profiles before deleting.",
            ));
        }
        let mut mutations = vec![workspace_mutation(&projection.workspace)?];
        for namespace in ["native-run-profiles", "native-scenario-profiles"] {
            let key = key(namespace, self.workspace_id);
            let record = self.application.catalog().raw(&key).await?;
            let expected = if namespace == "native-run-profiles" {
                profiles.revision
            } else {
                scenarios.revision
            };
            if record.as_ref().map(|r| r.revision) != expected {
                return Err(StorageError::Conflict);
            }
            mutations.push(RecordMutation {
                key,
                expected_revision: expected,
                value: record.and_then(|r| r.value),
            });
        }
        for id in &collections {
            if let Some(notes) = self.collection_notes().removal(*id).await? {
                mutations.push(notes);
            }
            let collection = projection
                .collections
                .iter()
                .find(|c| c.value.id == *id)
                .ok_or(StorageError::InvalidDocument)?;
            mutations.push(retired(
                collection_key(self.workspace_id, *id),
                collection.revision,
            ));
            self.retire_existing(
                &mut mutations,
                member_key(
                    self.workspace_id,
                    collection.value.parent_id,
                    &Member::Collection { id: *id },
                ),
                true,
            )
            .await?;
        }
        for id in &requests {
            if let Some(saved) = projection
                .requests
                .iter()
                .find(|r| r.saved.request_id == *id)
            {
                mutations.push(retired(
                    self.application.requests().definition_key(*id),
                    saved.saved.revision,
                ));
                self.retire_existing(&mut mutations, location_key(self.workspace_id, *id), true)
                    .await?;
                self.retire_existing(
                    &mut mutations,
                    member_key(
                        self.workspace_id,
                        saved.collection_id,
                        &Member::Request { id: *id },
                    ),
                    true,
                )
                .await?;
            }
            self.retire_existing(
                &mut mutations,
                crate::payload_examples::key(self.workspace_id, *id),
                false,
            )
            .await?;
        }
        let recovery = projection
            .recovery_drafts
            .iter()
            .filter(|draft| requests.contains(&draft.request_id))
            .collect::<Vec<_>>();
        for draft in &recovery {
            mutations.push(retired(
                self.application.requests().draft_key(draft.draft_id),
                draft.revision,
            ));
        }
        let mut defaults = self.http_defaults().load().await?;
        defaults.configuration.validate_owners(&projection)?;
        defaults
            .configuration
            .collections
            .retain(|id, _| !collections.contains(id));
        defaults
            .configuration
            .requests
            .retain(|id, _| !requests.contains(id));
        mutations.push(self.http_defaults().mutation(&defaults)?);
        let mut desktop = self.desktop.value.clone();
        for id in &requests {
            desktop = without_request(&desktop, *id);
        }
        let desktop_index = mutations.len();
        mutations.push(desktop_mutation(&desktop, Some(self.desktop.revision))?);
        validate_plan(&mutations)?;
        let editors = self.delete_editor_guards(&requests);
        let unsaved_requests = requests
            .iter()
            .filter(|id| self.editors.get(id).is_some_and(RequestEditor::is_dirty))
            .count();
        Ok(CatalogDeletePlan {
            workspace: self.workspace_id,
            summary: CatalogDeleteSummary {
                name,
                collections,
                requests,
                unsaved_requests,
                recovery_drafts: recovery.len(),
            },
            mutations,
            desktop,
            desktop_index,
            editors,
        })
    }

    pub async fn apply_catalog_delete(
        &mut self,
        plan: CatalogDeletePlan,
    ) -> Result<CatalogDeleteSummary, StorageError> {
        if plan.workspace != self.workspace_id
            || plan.editors != self.delete_editor_guards(&plan.summary.requests)
        {
            return Err(StorageError::Conflict);
        }
        let revisions = self.records.commit(&plan.mutations).await?;
        check_ack(&plan.mutations, &revisions)?;
        self.desktop = VersionedDesktopState {
            revision: revisions[plan.desktop_index],
            value: plan.desktop,
        };
        for id in &plan.summary.requests {
            self.editors.remove(id);
        }
        Ok(plan.summary)
    }

    fn delete_editor_guards(
        &self,
        requests: &[RequestId],
    ) -> Vec<(RequestId, DraftId, Revision, Option<RecordRevision>)> {
        requests
            .iter()
            .filter_map(|id| {
                self.editors.get(id).map(|editor| {
                    let capture = editor.capture();
                    (
                        *id,
                        capture.draft_id(),
                        capture.edit_revision(),
                        editor.recovery_revision(),
                    )
                })
            })
            .collect()
    }

    async fn retire_existing(
        &self,
        plan: &mut Vec<RecordMutation>,
        key: DocumentKey,
        required: bool,
    ) -> Result<(), StorageError> {
        let record = self.application.catalog().raw(&key).await?;
        if required && !record.as_ref().is_some_and(|r| r.value.is_some()) {
            return Err(StorageError::InvalidDocument);
        }
        if let Some(record) = record {
            plan.push(retired(key, record.revision));
        }
        Ok(())
    }
}

fn subtree(
    projection: &WorkspaceProjection,
    root: CollectionId,
) -> Result<Vec<CollectionId>, StorageError> {
    if !projection.collections.iter().any(|c| c.value.id == root) {
        return Err(StorageError::NotFound);
    }
    let mut result = vec![root];
    let mut cursor = 0;
    while cursor < result.len() {
        let parent = result[cursor];
        for child in projection
            .collections
            .iter()
            .filter(|c| c.value.parent_id == Some(parent))
        {
            if result.contains(&child.value.id) {
                return Err(StorageError::InvalidDocument);
            }
            result.push(child.value.id);
        }
        cursor += 1;
    }
    Ok(result)
}

fn invalid(message: &str) -> StorageError {
    StorageError::InvalidInput(message.into())
}

fn validate_plan(plan: &[RecordMutation]) -> Result<(), StorageError> {
    let mut keys = HashSet::new();
    let bytes = plan
        .iter()
        .map(|m| {
            m.key.namespace().len() + m.key.key().len() + m.value.as_ref().map_or(0, String::len)
        })
        .sum::<usize>();
    if plan.len() > MAX_MUTATIONS || bytes > MAX_BYTES {
        return Err(invalid(
            "This operation exceeds the atomic limit (1024 records / 4 MiB). Split the collection into smaller batches; nothing was changed.",
        ));
    }
    if plan.iter().any(|m| !keys.insert(&m.key)) {
        return Err(StorageError::InvalidDocument);
    }
    Ok(())
}

fn check_ack(plan: &[RecordMutation], revisions: &[RecordRevision]) -> Result<(), StorageError> {
    if plan.len() != revisions.len() {
        return Err(StorageError::Protocol(
            "Catalog acknowledgment is uncertain; reload before retrying".into(),
        ));
    }
    Ok(())
}
