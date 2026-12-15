//! Exact native target mutations and post-commit validation without activation capability.
use super::*;
use crate::{
    catalog::{
        collection_key, environment_key, location_key, member_key, mutation, workspace_key,
        RequestLocation,
    },
    desktop::{imported_desktop_mutation, DesktopState, DesktopTab},
    documents::{DocumentKey, StorageError},
    history::imported_history_mutation,
    records::{RecordMutation, RecordStoreHandle},
    requests::{imported_definition_mutation, imported_recovery_mutation},
};
use rustman_domain::{catalog::Member, catalog::Workspace, MigrationId, WorkspaceId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

mod lifecycle;
pub use lifecycle::*;

const TARGET_VERSION: u32 = 1;
const MAX_RECORD_BYTES: usize = 4 * 1024 * 1024;
const MAX_TRANSACTION_BYTES: usize = 8 * 1024 * 1024;
const MAX_TRANSACTION_RECORDS: usize = 64;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetMigrationDocument {
    version: u32,
    manifest: InventoryManifest,
    legacy_metadata: LegacyDesktopMetadata,
    resolution: Option<ResolutionReceipt>,
}

/// Secret-bearing mutations prepared before any target database is opened.
pub struct TargetMutationSet {
    migration_id: MigrationId,
    workspace_id: WorkspaceId,
    mutations: Vec<RecordMutation>,
    bytes: usize,
}

impl std::fmt::Debug for TargetMutationSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TargetMutationSet")
            .field("migration_id", &self.migration_id)
            .field("workspace_id", &self.workspace_id)
            .field("records", &self.mutations.len())
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

impl TargetMutationSet {
    pub fn build(
        manifest: &InventoryManifest,
        plan: &ConversionPlan,
        backup: &VerifiedBackup,
    ) -> Result<Self, StorageError> {
        let report = plan.dry_run(manifest, backup.source())?;
        if !report.fits_atomic_target || backup.receipt().migration_id != manifest.id {
            return Err(StorageError::InvalidInput(
                "Conversion input is not eligible for one atomic target transaction".into(),
            ));
        }
        let workspace = Workspace {
            network: None,
            tls_profiles: Vec::new(),
            id: plan.workspace_id,
            name: plan.workspace_name.clone(),
            selected_environment: plan.selected_environment,
        };
        let mut mutations = vec![
            mutation(workspace_key(plan.workspace_id), None, &workspace)?,
            encoded_mutation(
                migration_key(plan.migration_id),
                &TargetMigrationDocument {
                    version: TARGET_VERSION,
                    manifest: manifest.clone(),
                    legacy_metadata: plan.legacy_metadata.clone(),
                    resolution: plan.diagnostics.resolution.clone(),
                },
            )?,
        ];
        for planned in &plan.collections {
            let member = Member::Collection {
                id: planned.collection.id,
            };
            mutations.push(mutation(
                collection_key(plan.workspace_id, planned.collection.id),
                None,
                &planned.collection,
            )?);
            mutations.push(mutation(
                member_key(plan.workspace_id, None, &member),
                None,
                &member,
            )?);
        }
        for environment in &plan.environments {
            mutations.push(mutation(
                environment_key(plan.workspace_id, environment.id),
                None,
                environment,
            )?);
        }
        for request in &plan.saved_requests {
            let definition = request.definition.as_ref().ok_or_else(unresolved)?;
            let member = Member::Request { id: request.id };
            mutations.push(imported_definition_mutation(
                plan.workspace_id,
                request.id,
                definition,
            )?);
            mutations.push(mutation(
                member_key(plan.workspace_id, Some(request.collection_id), &member),
                None,
                &member,
            )?);
            mutations.push(mutation(
                location_key(plan.workspace_id, request.id),
                None,
                &RequestLocation {
                    workspace_id: plan.workspace_id,
                    request_id: request.id,
                    collection_id: Some(request.collection_id),
                },
            )?);
        }
        for draft in &plan.recovery_drafts {
            mutations.push(imported_recovery_mutation(
                plan.workspace_id,
                draft.request_id,
                draft.draft_id,
                draft.definition.as_ref().ok_or_else(unresolved)?,
            )?);
        }
        for entry in &plan.history {
            mutations.push(imported_history_mutation(entry)?);
        }
        if layout_present(&plan.layout) {
            mutations.push(imported_desktop_mutation(
                plan.migration_id,
                &desktop_state(plan)?,
            )?);
        }
        let bytes = validate_mutations(&mutations)?;
        if mutations.len() != report.record_count {
            return Err(StorageError::InvalidDocument);
        }
        Ok(Self {
            migration_id: plan.migration_id,
            workspace_id: plan.workspace_id,
            mutations,
            bytes,
        })
    }

    pub fn record_count(&self) -> usize {
        self.mutations.len()
    }

    pub fn encoded_bytes(&self) -> usize {
        self.bytes
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetReceipt {
    pub migration_id: MigrationId,
    pub workspace_id: WorkspaceId,
    pub records: usize,
    pub encoded_bytes: usize,
}

/// Writes once and reads every exact value back. It cannot select or activate the target.
pub struct ConversionTargetWriter {
    target: RecordStoreHandle,
}

impl ConversionTargetWriter {
    pub fn new(target: RecordStoreHandle) -> Self {
        Self { target }
    }

    pub async fn write(&self, plan: &TargetMutationSet) -> Result<TargetReceipt, StorageError> {
        let revisions = self.target.commit(&plan.mutations).await?;
        if revisions.len() != plan.mutations.len() {
            return Err(StorageError::Protocol(
                "Invalid target transaction acknowledgment".into(),
            ));
        }
        let keys: Vec<_> = plan
            .mutations
            .iter()
            .map(|mutation| mutation.key.clone())
            .collect();
        let records = self.target.read(&keys).await?;
        if records.len() != plan.mutations.len()
            || records.iter().zip(&plan.mutations).zip(&revisions).any(
                |((record, expected), revision)| {
                    record.as_ref().is_none_or(|record| {
                        record.revision != *revision || record.value != expected.value
                    })
                },
            )
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(TargetReceipt {
            migration_id: plan.migration_id,
            workspace_id: plan.workspace_id,
            records: plan.mutations.len(),
            encoded_bytes: plan.bytes,
        })
    }

    async fn validate_existing(
        &self,
        plan: &TargetMutationSet,
        receipt: &TargetReceipt,
    ) -> Result<(), StorageError> {
        if receipt.migration_id != plan.migration_id
            || receipt.workspace_id != plan.workspace_id
            || receipt.records != plan.mutations.len()
            || receipt.encoded_bytes != plan.bytes
        {
            return Err(StorageError::InvalidDocument);
        }
        let keys: Vec<_> = plan
            .mutations
            .iter()
            .map(|mutation| mutation.key.clone())
            .collect();
        let records = self.target.read(&keys).await?;
        if records.len() != plan.mutations.len()
            || records
                .iter()
                .zip(&plan.mutations)
                .any(|(record, expected)| {
                    record
                        .as_ref()
                        .is_none_or(|record| record.value != expected.value)
                })
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }
}

fn validate_mutations(mutations: &[RecordMutation]) -> Result<usize, StorageError> {
    let mut keys = HashSet::new();
    let mut bytes = 0_usize;
    if mutations.is_empty() || mutations.len() > MAX_TRANSACTION_RECORDS {
        return Err(oversized());
    }
    for mutation in mutations {
        let value = mutation.value.as_ref().ok_or_else(oversized)?;
        if mutation.expected_revision.is_some()
            || value.len() > MAX_RECORD_BYTES
            || !keys.insert((mutation.key.namespace(), mutation.key.key()))
        {
            return Err(oversized());
        }
        bytes = bytes.checked_add(value.len()).ok_or_else(oversized)?;
    }
    if bytes > MAX_TRANSACTION_BYTES {
        return Err(oversized());
    }
    Ok(bytes)
}

fn encoded_mutation(
    key: DocumentKey,
    value: &impl Serialize,
) -> Result<RecordMutation, StorageError> {
    Ok(RecordMutation {
        key,
        expected_revision: None,
        value: Some(serde_json::to_string(value).map_err(|_| StorageError::InvalidDocument)?),
    })
}

fn migration_key(id: MigrationId) -> DocumentKey {
    DocumentKey::new("native-migration", id.to_string()).expect("bounded migration identity")
}

fn layout_present(layout: &DesktopLayout) -> bool {
    layout.session.is_some()
        || !layout.rest_open_requests.is_empty()
        || layout.rest_active_request.is_some()
}

fn desktop_state(plan: &ConversionPlan) -> Result<DesktopState, StorageError> {
    let draft_ids: std::collections::HashMap<_, _> = plan
        .recovery_drafts
        .iter()
        .map(|draft| (draft.request_id, draft.draft_id))
        .collect();
    let open_requests = plan
        .layout
        .rest_open_requests
        .iter()
        .flatten()
        .map(|request_id| DesktopTab {
            request_id: *request_id,
            recovery_draft: draft_ids.get(request_id).copied(),
        })
        .collect();
    let mut preferences = std::collections::BTreeMap::new();
    if let Some(session) = &plan.layout.session {
        for (key, value) in [
            ("module.active", session.active_module.to_string()),
            ("sidebar.active", session.right_sidebar_tab.to_string()),
            ("rest.request_tab", session.request_pane_tab.to_string()),
            ("rest.response_tab", session.response_pane_tab.to_string()),
            ("graphql.tab", session.graphql_tab.to_string()),
            (
                "graphql.response_tab",
                session.graphql_response_tab.to_string(),
            ),
            ("realtime.mode", session.realtime_mode.to_string()),
            ("realtime.tab", session.realtime_tab.to_string()),
            ("industrial.mode", session.industrial_mode.to_string()),
            ("theme.background", session.background.clone()),
            ("theme.accent", session.accent.clone()),
            ("navigation.expanded", session.expand_navigation.to_string()),
            ("sidebar.left", session.sidebar_on_left.to_string()),
            (
                "mqtt.log_tabs",
                serde_json::to_string(&session.mqtt_log_tabs)
                    .map_err(|_| StorageError::InvalidDocument)?,
            ),
            (
                "mqtt.active_subscription",
                session.mqtt_active_subscription.to_string(),
            ),
            ("mqtt.active_log", session.mqtt_active_log.to_string()),
        ] {
            preferences.insert(key.into(), value);
        }
        if let Some(request_id) = session.graphql_active_request {
            preferences.insert("graphql.active_request".into(), request_id.to_string());
        }
    }
    let state = DesktopState {
        workspace_id: plan.workspace_id,
        open_requests,
        active_request: plan.layout.rest_active_request,
        preferences,
        opaque_host_state: plan
            .layout
            .session
            .as_ref()
            .map(|session| session.opaque_host_state.clone()),
    };
    state.validate()?;
    Ok(state)
}

fn unresolved() -> StorageError {
    StorageError::InvalidInput("Unresolved conversion entity cannot be written".into())
}

fn oversized() -> StorageError {
    StorageError::InvalidInput("Invalid or oversized target transaction".into())
}
