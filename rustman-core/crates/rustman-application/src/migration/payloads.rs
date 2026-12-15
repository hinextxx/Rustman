//! In-memory conversion input only. There is intentionally no write or activation operation.
use rustman_domain::{
    history::HistoryEntry,
    request::{InputRow, InputValue, RequestDefinition},
    DraftId, MigrationId, RequestId, WorkspaceId,
};

pub struct MappedRequest {
    pub id: RequestId,
    pub draft_id: DraftId,
    pub definition: RequestDefinition,
}
pub struct VariableScope {
    pub request_id: RequestId,
    pub rows: Vec<InputRow>,
}
pub struct WebSocketProtocolScope {
    pub request_id: RequestId,
    pub rows: Vec<InputValue>,
}
pub struct SupplementalSelection {
    pub graphql_active: Option<RequestId>,
    pub mqtt_log_tabs: Vec<String>,
    pub mqtt_active_subscription: usize,
    pub mqtt_active_log: usize,
}
pub struct SupplementalPayloads {
    pub migration_id: MigrationId,
    pub workspace_id: WorkspaceId,
    pub requests: Vec<MappedRequest>,
    pub history: Vec<HistoryEntry>,
    /// Must be attached atomically to the owning saved request or recovery draft during conversion.
    pub variables: Vec<VariableScope>,
    pub websocket_protocols: Vec<WebSocketProtocolScope>,
    pub selection: Option<SupplementalSelection>,
}
impl std::fmt::Debug for SupplementalPayloads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SupplementalPayloads")
            .field("requests", &self.requests.len())
            .field("history", &self.history.len())
            .finish_non_exhaustive()
    }
}
