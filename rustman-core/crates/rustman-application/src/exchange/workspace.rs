use super::DesktopWorkspace;
use crate::{
    catalog::{
        collection_key, environment_key, location_key, member_key, mutation, workspace_mutation,
        RequestLocation,
    },
    documents::StorageError,
    exchange::{
        invalid, CollectionExportScope, PreparedCollectionExport, ConflictPolicy, CredentialPolicy, ExchangeCollection, ExchangeDocument,
        ExchangeEntry, ExchangeEnvironment, ExchangePlan, ExchangePreview, ExchangeRequest,
        MAX_EXCHANGE_MUTATIONS,
    },
};
use rustman_domain::{
    catalog::{Collection, Environment, EnvironmentEntry, Member},
    CollectionId, EnvironmentEntryId, EnvironmentId, RequestId,
};
use std::collections::{HashMap, HashSet};

impl DesktopWorkspace {
    pub async fn export_collections(
        &self,
        policy: CredentialPolicy,
    ) -> Result<String, StorageError> {
        Ok(self.prepare_collection_export(CollectionExportScope::All, policy).await?.into_content())
    }

    pub async fn prepare_collection_export(
        &self, scope: CollectionExportScope, policy: CredentialPolicy,
    ) -> Result<PreparedCollectionExport, StorageError> {
        let mut projection = self.application.projection().await?;
        let defaults = self.http_defaults().load().await?.configuration;
        defaults.validate_owners(&projection)?;
        if self.application.catalog().workspace(self.workspace_id).await?.revision != projection.workspace.revision { return Err(StorageError::Conflict); }
        scope.apply(&mut projection)?;
        let request_ids = projection.requests.iter().map(|r| r.saved.request_id).collect::<Vec<_>>();
        let ids: HashMap<_, _> = projection
            .collections
            .iter()
            .enumerate()
            .map(|(index, collection)| (collection.value.id, index as u32))
            .collect();
        let mut document = ExchangeDocument {
            format: "rustman-collections".into(),
            version: 1,
            credentials_included: false,
            collections: projection
                .collections
                .iter()
                .map(|collection| ExchangeCollection {
                    id: ids[&collection.value.id],
                    parent: collection.value.parent_id.map(|id| ids[&id]),
                    name: collection.value.name.clone(),
                })
                .collect(),
            requests: projection
                .requests
                .into_iter()
                .map(|request| ExchangeRequest {
                    collection: request.collection_id.map(|id| ids[&id]),
                    definition: request.saved.definition,
                })
                .collect(),
            environments: projection
                .environments
                .into_iter()
                .map(|environment| ExchangeEnvironment {
                    name: environment.value.name,
                    entries: environment
                        .value
                        .entries
                        .into_iter()
                        .map(|entry| ExchangeEntry {
                            key: entry.key,
                            value: entry.value,
                            enabled: entry.enabled,
                        })
                        .collect(),
                })
                .collect(),
        };
        document.apply_policy(policy);
        document.invalidate_local_tls();
        let mut authoring = Vec::new();
        for (index, id) in request_ids.iter().enumerate() {
            let notes = self.application.requests().saved_authoring(*id).await?;
            if !notes.is_empty() { authoring.push((index, notes)); }
        }
        let mut collection_notes = Vec::new();
        for (id, index) in &ids {
            let notes = self.collection_notes().load(*id).await?;
            if !notes.text.is_empty() { collection_notes.push((*index, notes.text)); }
        }
        collection_notes.sort_by_key(|(index, _)| *index);
        if self.application.catalog().workspace(self.workspace_id).await?.revision != projection.workspace.revision {
            return Err(StorageError::Conflict);
        }
        let content = crate::http_defaults::exchange::encode(&document, &defaults, &ids, &request_ids, policy, authoring, collection_notes)?;
        let preview = ExchangePreview {
            profiles: 0, collections: document.collections.len(), requests: document.requests.len(),
            environments: document.environments.len(), credentials_included: document.credentials_included,
            requirements: vec!["Saved snapshot frozen for this export; unsaved changes and runtime data are excluded.".into()],
            changes: document.collections.iter().map(|c| format!("Collection: {}", c.name))
                .chain(document.requests.iter().map(|r| format!("Request: {}", r.definition.name)))
                .chain(document.environments.iter().map(|e| format!("Environment: {}", e.name))).collect(),
        };
        Ok(PreparedCollectionExport { preview, content })
    }

    pub async fn preview_collection_import(
        &self,
        input: &str,
        policy: ConflictPolicy,
    ) -> Result<ExchangePlan, StorageError> {
        let (input, defaults) = crate::http_defaults::exchange::decode(input)?;
        let mut document = ExchangeDocument::parse(&input)?;
        if !document.credentials_included {
            document.apply_policy(CredentialPolicy::Exclude);
        }
        let mut plan = self.prepare_import_document(document, policy).await?;
        crate::http_defaults::exchange::append_import(&self.http_defaults(), &mut plan, defaults).await?;
        Ok(plan)
    }

    pub(crate) async fn prepare_import_document(
        &self,
        mut document: ExchangeDocument,
        policy: ConflictPolicy,
    ) -> Result<ExchangePlan, StorageError> {
        document.validate()?;
        let projection = self.application.projection().await?;
        let current_count = projection.collections.len()
            + projection.requests.len()
            + projection.environments.len()
            + projection.history.len()
            + projection.recovery_drafts.len();
        if current_count
            + document.collections.len()
            + document.requests.len()
            + document.environments.len()
            > 10_000
        {
            return Err(invalid("Import would exceed the workspace entity limit"));
        }
        let mut collection_names: HashSet<_> = projection
            .collections
            .iter()
            .filter(|c| c.value.parent_id.is_none())
            .map(|c| c.value.name.trim().to_string())
            .collect();
        let mut environment_names: HashSet<_> = projection
            .environments
            .iter()
            .map(|e| e.value.name.trim().to_string())
            .collect();
        let mut preview = ExchangePreview {
            profiles: 0,
            requirements: vec![],
            collections: document.collections.len(),
            requests: document.requests.len(),
            environments: document.environments.len(),
            changes: Vec::new(),
            credentials_included: document.credentials_included,
        };
        for collection in &mut document.collections {
            if collection.parent.is_none() {
                allocate_name(
                    &mut collection.name,
                    &mut collection_names,
                    policy,
                    &mut preview.changes,
                )?;
            }
        }
        for environment in &mut document.environments {
            allocate_name(
                &mut environment.name,
                &mut environment_names,
                policy,
                &mut preview.changes,
            )?;
        }
        let ids: HashMap<_, _> = document
            .collections
            .iter()
            .map(|c| (c.id, CollectionId::new()))
            .collect();
        let mut mutations = vec![workspace_mutation(&projection.workspace)?];
        for collection in document.collections {
            let value = Collection {
                id: ids[&collection.id],
                workspace_id: self.workspace_id,
                parent_id: collection.parent.map(|id| ids[&id]),
                name: collection.name,
            };
            let member = Member::Collection { id: value.id };
            mutations.push(mutation(
                collection_key(self.workspace_id, value.id),
                None,
                &value,
            )?);
            mutations.push(mutation(
                member_key(self.workspace_id, value.parent_id, &member),
                None,
                &member,
            )?);
        }
        let mut imported_requests = vec![];
        let mut imported_environments = vec![];
        for request in document.requests {
            let id = RequestId::new();
            imported_requests.push(id);
            let collection = request.collection.map(|id| ids[&id]);
            let member = Member::Request { id };
            mutations.push(
                self.application
                    .requests()
                    .imported_definition_mutation(id, &request.definition)?,
            );
            mutations.push(mutation(
                member_key(self.workspace_id, collection, &member),
                None,
                &member,
            )?);
            mutations.push(mutation(
                location_key(self.workspace_id, id),
                None,
                &RequestLocation {
                    workspace_id: self.workspace_id,
                    request_id: id,
                    collection_id: collection,
                },
            )?);
        }
        for environment in document.environments {
            let value = Environment {
                id: EnvironmentId::new(),
                workspace_id: self.workspace_id,
                name: environment.name,
                entries: environment
                    .entries
                    .into_iter()
                    .map(|entry| EnvironmentEntry {
                        id: EnvironmentEntryId::new(),
                        key: entry.key,
                        value: entry.value,
                        enabled: entry.enabled,
                    })
                    .collect(),
            };
            imported_environments.push(value.id);
            value.validate().map_err(invalid)?;
            mutations.push(mutation(
                environment_key(self.workspace_id, value.id),
                None,
                &value,
            )?);
        }
        if mutations.len() > MAX_EXCHANGE_MUTATIONS
            || mutations
                .iter()
                .map(|m| m.value.as_ref().map_or(0, String::len))
                .sum::<usize>()
                > 4 * 1024 * 1024
        {
            return Err(invalid(
                "Native exchange exceeds the atomic transaction budget",
            ));
        }
        let plan = ExchangePlan {
            preview,
            workspace: self.workspace_id,
            mutations,
            imported: crate::exchange::ImportedIds {
                collections: ids,
                requests: imported_requests,
                environments: imported_environments,
            },
        };
        Ok(plan)
    }

    pub async fn import_collections(
        &self,
        plan: ExchangePlan,
    ) -> Result<ExchangePreview, StorageError> {
        if plan.workspace != self.workspace_id {
            return Err(invalid("Import preview belongs to another workspace"));
        }
        // The workspace revision fences concurrent edits; all new records are inserted
        // in the same transaction, never via compensating per-row rollback.
        let revisions = self.records.commit(&plan.mutations).await?;
        if revisions.len() != plan.mutations.len() {
            return Err(StorageError::Protocol(
                "Import acknowledgment is uncertain; reload before retrying".into(),
            ));
        }
        Ok(plan.preview)
    }
}

fn allocate_name(
    name: &mut String,
    used: &mut HashSet<String>,
    policy: ConflictPolicy,
    changes: &mut Vec<String>,
) -> Result<(), StorageError> {
    if used.insert(name.trim().to_string()) {
        return Ok(());
    }
    if policy == ConflictPolicy::Reject {
        return Err(invalid("A root collection or environment name conflicts; choose Import as copies or rename before importing"));
    }
    for index in 1..=10_000 {
        let suffix = format!(" (imported {index})");
        let mut end = name.len().min(512 - suffix.len());
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        let candidate = format!("{}{suffix}", name[..end].trim_end());
        if used.insert(candidate.trim().to_string()) {
            changes.push(format!("Renamed {name} to {candidate}"));
            *name = candidate;
            return Ok(());
        }
    }
    Err(invalid("Could not allocate an imported name"))
}
