use rustman_domain::{CollectionId, EnvironmentEntryId, EnvironmentId, RequestId, WorkspaceId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    Warning,
    Blocker,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum SourceLocation {
    Workspace,
    Collection { index: usize },
    Request { collection: usize, index: usize },
    Environment { index: usize },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IssueCode {
    InvalidName,
    InvalidEnvironment,
    InvalidEnvironmentSelection,
    UnmappedRequest,
    UnknownOrMalformedField,
    UnsupportedInput,
    InvalidRequestPolicy,
    TemplateDependentMultipart,
    ArchivedResponse,
    ArchivedWebSocketMessages,
    WebSocketComposerStoredSeparately,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MigrationIssue {
    pub location: SourceLocation,
    pub severity: Severity,
    pub code: IssueCode,
}
impl MigrationIssue {
    pub fn blocker(location: SourceLocation, code: IssueCode) -> Self {
        Self {
            location,
            severity: Severity::Blocker,
            code,
        }
    }
    pub fn warning(location: SourceLocation, code: IssueCode) -> Self {
        Self {
            location,
            severity: Severity::Warning,
            code,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewCounts {
    pub collections: usize,
    pub requests: usize,
    pub http: usize,
    pub websocket: usize,
    pub unmapped_requests: usize,
    pub environments: usize,
    pub entries: usize,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionMapping {
    pub id: CollectionId,
    pub requests: Vec<RequestId>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentMapping {
    pub id: EnvironmentId,
    pub entries: Vec<EnvironmentEntryId>,
}

/// Only identities, numeric source positions, counts, and static diagnostic codes may be displayed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewReport {
    pub version: u32,
    pub workspace_id: WorkspaceId,
    pub collections: Vec<CollectionMapping>,
    pub environments: Vec<EnvironmentMapping>,
    pub selected_environment: Option<EnvironmentId>,
    pub counts: PreviewCounts,
    pub blocker_count: usize,
    pub issues: Vec<MigrationIssue>,
    pub omitted_issues: usize,
}
impl PreviewReport {
    pub fn display_text(&self) -> String {
        let mut text = format!("Read-only preview of the saved project. No data was changed.\n\nCollections: {}\nRequests: {} (HTTP: {}, WebSocket: {}, unmapped: {})\nEnvironments: {} (entries: {})\nSource blockers: {}\n\nThis is NOT migration approval. Activation is unavailable.\nRemaining gates: complete draft/session/history inventory, durable source fingerprints, quiescent backup, separate target database, validation, and recoverable activation.\n\nUnsaved editor state and external legacy files are not included. WebSocket composer settings live outside the saved project.\n\nDiagnostics:\n", self.counts.collections, self.counts.requests, self.counts.http, self.counts.websocket, self.counts.unmapped_requests, self.counts.environments, self.counts.entries, self.blocker_count);
        for issue in self.issues.iter().take(24) {
            text.push_str(&format!(
                "{:?}: {:?} at {:?}\n",
                issue.severity, issue.code, issue.location
            ));
        }
        let hidden = self.omitted_issues + self.issues.len().saturating_sub(24);
        if hidden > 0 {
            text.push_str(&format!("{hidden} additional diagnostics omitted.\n"));
        }
        if self.issues.is_empty() {
            text.push_str("No source mapping issues found; activation gates still apply.\n");
        }
        text
    }
}
