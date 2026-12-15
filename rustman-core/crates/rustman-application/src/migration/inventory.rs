use super::{
    DryRunCode, MigrationIssue, PreviewReport, Severity, SourceBundle, SourceDocument,
    SourceFingerprint, MAX_ENTITIES, MAX_ISSUES,
};
use crate::documents::StorageError;
use rustman_domain::{DraftId, ExecutionId, MigrationId, RequestId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InventoryArea {
    Document,
    Draft,
    History,
    Graphql,
    Variables,
    WebSocketProtocols,
    Realtime,
    Selection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InventoryCode {
    MissingDocument,
    RedactedCredentials,
    InvalidReference,
    DuplicateIdentity,
    UnmappedInput,
    NativeDefinitionPending,
    ArchivePolicyPending,
    ComposerNotPersisted,
    ScriptPolicyPending,
    MetadataPolicyPending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryIssue {
    pub document: SourceDocument,
    pub area: InventoryArea,
    pub index: Option<usize>,
    pub code: InventoryCode,
    pub severity: Severity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftMapping {
    pub request_id: RequestId,
    pub draft_id: DraftId,
    /// Input passed the strict round trip. This does not imply conversion or execution approval.
    pub representable: bool,
    pub websocket: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditorMapping {
    pub request_id: RequestId,
    pub draft_id: DraftId,
}

/// Map scopes use lexical source-key order; ordered rows retain their numeric source position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeMapping {
    pub request_id: Option<RequestId>,
    pub rows: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupplementalInventory {
    pub drafts: Vec<DraftMapping>,
    pub history: Vec<ExecutionId>,
    pub graphql: Vec<EditorMapping>,
    pub variable_scopes: Vec<ScopeMapping>,
    pub websocket_protocol_scopes: Vec<ScopeMapping>,
    pub realtime: Vec<EditorMapping>,
    pub open_requests: Vec<Option<RequestId>>,
    pub active_request: Option<RequestId>,
    pub issues: Vec<InventoryIssue>,
    pub blocker_count: usize,
    pub omitted_issues: usize,
    pub payloads: Option<PayloadCounts>,
    pub plan: Option<PlanCounts>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayloadCounts {
    pub requests: usize,
    pub history: usize,
    pub variable_scopes: usize,
    pub websocket_protocol_scopes: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanCounts {
    pub fits_atomic_target: bool,
    pub entities: usize,
    pub records: usize,
    pub estimated_bytes: usize,
    pub blockers: usize,
    pub issues: Vec<DryRunCode>,
}
impl SupplementalInventory {
    pub fn push_issue(&mut self, issue: InventoryIssue) {
        if issue.severity == Severity::Blocker {
            self.blocker_count += 1;
        }
        if self.issues.len() < MAX_ISSUES {
            self.issues.push(issue);
        } else {
            self.omitted_issues += 1;
        }
    }
}

/// A durable inventory only: no target database, conversion payload, or activation capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryManifest {
    pub version: u32,
    pub id: MigrationId,
    pub sources: Vec<SourceFingerprint>,
    pub project: PreviewReport,
    pub supplements: SupplementalInventory,
}
impl InventoryManifest {
    pub fn new(
        bundle: &SourceBundle,
        project: PreviewReport,
        supplements: SupplementalInventory,
    ) -> Result<Self, StorageError> {
        let manifest = Self {
            version: 3,
            id: MigrationId::new(),
            sources: bundle.fingerprints(),
            project,
            supplements,
        };
        manifest.validate()?;
        Ok(manifest)
    }
    pub fn matches_source(&self, bundle: &SourceBundle) -> bool {
        self.sources == bundle.fingerprints()
    }

    pub fn display_text(&self) -> String {
        let p = &self.project;
        let mut text = format!(
            "Read-only preview of the saved workspace. No data was changed.\n\nCollections: {}\nRequests: {} (HTTP: {}, WebSocket: {}, unmapped: {})\nEnvironments: {} (entries: {})\nProject blockers: {}\n",
            p.counts.collections, p.counts.requests, p.counts.http, p.counts.websocket,
            p.counts.unmapped_requests, p.counts.environments, p.counts.entries, p.blocker_count,
        );
        for issue in p.issues.iter().take(24) {
            text.push_str(&format!(
                "{:?}: {:?} at {:?}\n",
                issue.severity, issue.code, issue.location
            ));
        }
        let hidden = p.omitted_issues + p.issues.len().saturating_sub(24);
        if hidden > 0 {
            text.push_str(&format!(
                "{hidden} additional project diagnostics omitted.\n"
            ));
        }
        text.push_str("\nSaved-document inventory (read-only):\n");
        for source in &self.sources {
            text.push_str(&format!(
                "{:?}: {}\n",
                source.document,
                if source.byte_len.is_some() {
                    "present"
                } else {
                    "missing"
                }
            ));
        }
        let s = &self.supplements;
        text.push_str(&format!("\nRecovery drafts: {} (representable: {})\nHistory entries: {}\nGraphQL tabs: {}\nRealtime definitions: {}\nVariable scopes: {} (rows: {})\nWebSocket protocol scopes: {}\nSupplemental blockers: {}\n", s.drafts.len(), s.drafts.iter().filter(|d| d.representable).count(), s.history.len(), s.graphql.len(), s.realtime.len(), s.variable_scopes.len(), s.variable_scopes.iter().map(|s| s.rows).sum::<usize>(), s.websocket_protocol_scopes.len(), s.blocker_count));
        for issue in s.issues.iter().take(24) {
            text.push_str(&format!(
                "{:?}: {:?} in {:?}/{:?} at {:?}\n",
                issue.severity, issue.code, issue.document, issue.area, issue.index
            ));
        }
        let hidden = s.omitted_issues + s.issues.len().saturating_sub(24);
        if hidden > 0 {
            text.push_str(&format!(
                "{hidden} additional supplemental diagnostics omitted.\n"
            ));
        }
        match &s.payloads {
            Some(counts) => text.push_str(&format!("\nNative input mapping checked (memory only): {} network definitions, {} history archives, {} variable scopes, {} WebSocket protocol scopes. Missing credentials stay explicitly unavailable. No requests were sent and no native records were saved.\n", counts.requests, counts.history, counts.variable_scopes, counts.websocket_protocol_scopes)),
            None => text.push_str("\nNative input mapping is blocked by unsupported input or invalid references. No native records were saved.\n"),
        }
        match &s.plan {
            Some(plan) => text.push_str(&format!("Conversion dry run (memory only): {} entities, {} target records, {} estimated bytes, {} blockers; fits one atomic target transaction: {}. No target was opened or written.\n", plan.entities, plan.records, plan.estimated_bytes, plan.blockers, plan.fits_atomic_target)),
            None => text.push_str("Conversion dry run is unavailable because the candidate could not be built exactly. No target was opened or written.\n"),
        }
        text.push_str("\nSource SHA-256 fingerprints captured for four known documents. This UI does not save a manifest. Reads are not a transactional snapshot; writers must be stopped before conversion.\nUnsaved credentials, global runtime variables, script policy, external files, and unknown document namespaces are outside this inventory.\nNative mapping policies, a quiescent backup, separate target database, validation, and recoverable activation are still required. This is NOT migration approval. Activation is unavailable.\n");
        text
    }

    pub fn validate(&self) -> Result<(), StorageError> {
        super::validation::validate(self)
    }
}

pub(super) fn retained_blockers(issues: &[MigrationIssue]) -> usize {
    issues
        .iter()
        .filter(|i| i.severity == Severity::Blocker)
        .count()
}

pub(super) fn invalid() -> StorageError {
    StorageError::InvalidDocument
}

pub(super) fn checked_total(parts: impl IntoIterator<Item = usize>) -> Result<usize, StorageError> {
    parts.into_iter().try_fold(0_usize, |sum, n| {
        sum.checked_add(n)
            .filter(|sum| *sum <= MAX_ENTITIES)
            .ok_or_else(invalid)
    })
}
