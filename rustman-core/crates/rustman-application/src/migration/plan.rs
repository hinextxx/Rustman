//! Secret-bearing in-memory conversion candidates with no storage or activation capability.
use super::*;
use rustman_domain::{
    catalog::{Collection, Environment},
    history::HistoryEntry,
    request::{InputRow, InputValue, RequestDefinition},
    CollectionId, DraftId, EnvironmentId, MigrationId, RequestId, WorkspaceId,
};
use serde::{Deserialize, Serialize};

const PLAN_VERSION: u32 = 1;
const MAX_RECORD_BYTES: usize = 4 * 1024 * 1024;
const MAX_TRANSACTION_BYTES: usize = 8 * 1024 * 1024;
const MAX_TRANSACTION_RECORDS: usize = 64;

#[derive(Clone, PartialEq, Eq)]
pub struct ConversionPlan {
    pub version: u32,
    pub migration_id: MigrationId,
    pub provenance: Vec<SourceFingerprint>,
    pub workspace_id: WorkspaceId,
    pub workspace_name: String,
    pub selected_environment: Option<EnvironmentId>,
    pub collections: Vec<PlannedCollection>,
    pub environments: Vec<Environment>,
    pub saved_requests: Vec<PlannedRequest>,
    pub recovery_drafts: Vec<PlannedDraft>,
    pub history: Vec<HistoryEntry>,
    pub layout: DesktopLayout,
    pub legacy_metadata: LegacyDesktopMetadata,
    pub diagnostics: PlanDiagnostics,
}
impl std::fmt::Debug for ConversionPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConversionPlan")
            .field("collections", &self.collections.len())
            .field("environments", &self.environments.len())
            .field("saved_requests", &self.saved_requests.len())
            .field("recovery_drafts", &self.recovery_drafts.len())
            .field("history", &self.history.len())
            .field("blockers", &self.diagnostics.blocker_count)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PlannedCollection {
    pub collection: Collection,
    pub source_index: usize,
}
#[derive(Clone, PartialEq, Eq)]
pub struct PlannedRequest {
    pub id: RequestId,
    pub collection_id: CollectionId,
    pub source_collection: usize,
    pub source_index: usize,
    pub definition: Option<RequestDefinition>,
    pub unresolved_variables: Vec<InputRow>,
    pub unresolved_websocket_protocols: Vec<InputValue>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftOrigin {
    Rest,
    Graphql,
    Sse,
    SocketIo,
    Mqtt,
}
#[derive(Clone, PartialEq, Eq)]
pub struct PlannedDraft {
    pub request_id: RequestId,
    pub draft_id: DraftId,
    pub source_index: usize,
    pub origin: DraftOrigin,
    pub definition: Option<RequestDefinition>,
    pub unresolved_variables: Vec<InputRow>,
    pub unresolved_websocket_protocols: Vec<InputValue>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopLayout {
    pub session: Option<SessionLayout>,
    pub rest_open_requests: Vec<Option<RequestId>>,
    pub rest_active_request: Option<RequestId>,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyDesktopMetadata {
    pub collections: Vec<LegacyCollectionMetadata>,
    pub environment_paths: Vec<LegacyEnvironmentPath>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyCollectionMetadata {
    pub source_index: usize,
    pub last_position: Option<usize>,
    pub path: String,
    pub format: LegacyCollectionFormat,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LegacyCollectionFormat {
    Json,
    Yaml,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyEnvironmentPath {
    pub source_index: usize,
    pub path: String,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionLayout {
    pub active_module: usize,
    pub right_sidebar_tab: usize,
    pub request_pane_tab: usize,
    pub response_pane_tab: usize,
    pub graphql_tab: usize,
    pub graphql_response_tab: usize,
    pub realtime_mode: usize,
    pub realtime_tab: usize,
    pub industrial_mode: usize,
    pub background: String,
    pub accent: String,
    pub expand_navigation: bool,
    pub sidebar_on_left: bool,
    pub graphql_active_request: Option<RequestId>,
    pub mqtt_log_tabs: Vec<String>,
    pub mqtt_active_subscription: usize,
    pub mqtt_active_log: usize,
    /// Exact bounded GUI state preserved for one-time import by the desktop host.
    pub opaque_host_state: String,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanDiagnostics {
    pub project: Vec<MigrationIssue>,
    pub supplemental: Vec<InventoryIssue>,
    pub blocker_count: usize,
    pub omitted_issues: usize,
    pub resolution: Option<ResolutionReceipt>,
}
mod dry_run;
pub use dry_run::*;
mod validation;

impl ConversionPlan {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        manifest: &InventoryManifest,
        workspace_name: String,
        collections: Vec<PlannedCollection>,
        environments: Vec<Environment>,
        saved_requests: Vec<PlannedRequest>,
        recovery_drafts: Vec<PlannedDraft>,
        history: Vec<HistoryEntry>,
        layout: DesktopLayout,
        legacy_metadata: LegacyDesktopMetadata,
    ) -> Self {
        Self {
            version: PLAN_VERSION,
            migration_id: manifest.id,
            provenance: manifest.sources.clone(),
            workspace_id: manifest.project.workspace_id,
            workspace_name,
            selected_environment: manifest.project.selected_environment,
            collections,
            environments,
            saved_requests,
            recovery_drafts,
            history,
            layout,
            legacy_metadata,
            diagnostics: PlanDiagnostics {
                project: manifest.project.issues.clone(),
                supplemental: manifest.supplements.issues.clone(),
                blocker_count: manifest.project.blocker_count + manifest.supplements.blocker_count,
                omitted_issues: manifest.project.omitted_issues
                    + manifest.supplements.omitted_issues,
                resolution: None,
            },
        }
    }

    pub fn apply_resolution(
        &mut self,
        manifest: &InventoryManifest,
        resolution: ResolutionReceipt,
    ) -> Result<(), crate::documents::StorageError> {
        resolution.validate(manifest)?;
        self.diagnostics.resolution = Some(resolution);
        Ok(())
    }
}
