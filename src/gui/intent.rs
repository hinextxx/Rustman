use std::path::PathBuf;

mod admission;
pub(crate) use admission::{intent_channel, GuiIntentReceiver, GuiIntentSender};

use rustman_application::domain::request::MqttQos;

use crate::gui::export::RequestExportFormat;
use crate::gui::snapshot::{AuthorizationItem, KeyValueItem, RequestBodyItem};

#[derive(Clone, Debug)]
pub struct SavedItemMove {
    pub workspace: rustman_application::domain::WorkspaceId,
    pub item: rustman_application::domain::catalog::Member,
    pub expected_parent: Option<rustman_application::domain::CollectionId>,
    pub destination: Option<rustman_application::domain::CollectionId>,
}

#[derive(Clone)]
pub struct GraphqlRequestUpdate {
    pub name: String,
    pub url: String,
    pub query: String,
    pub variables: String,
    pub operation_name: String,
    pub headers: Vec<KeyValueItem>,
    pub auth_enabled: bool,
    pub auth_type: String,
    pub auth_username: String,
    pub auth_password: String,
    pub auth_token: String,
}

impl std::fmt::Debug for GraphqlRequestUpdate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GraphqlRequestUpdate")
            .field("name", &self.name)
            .field("url", &self.url)
            .field("query", &self.query)
            .field("variables", &self.variables)
            .field("operation_name", &self.operation_name)
            .field("headers", &self.headers)
            .field("auth_enabled", &self.auth_enabled)
            .field("auth_type", &self.auth_type)
            .field("auth_username", &self.auth_username)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct SseRequestUpdate {
    pub url: String,
    pub event_type: String,
}

#[derive(Clone)]
pub struct SocketIoRequestUpdate {
    pub url: String,
    pub path: String,
    pub event: String,
    pub message: String,
    pub auth_enabled: bool,
    pub auth_type: String,
    pub auth_token: String,
}

impl std::fmt::Debug for SocketIoRequestUpdate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SocketIoRequestUpdate")
            .field("url", &self.url)
            .field("path", &self.path)
            .field("event", &self.event)
            .field("message", &self.message)
            .field("auth_enabled", &self.auth_enabled)
            .field("auth_type", &self.auth_type)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct MqttSubscriptionUpdate {
    pub topic: String,
    pub qos: MqttQos,
}

#[derive(Clone)]
pub struct MqttRequestUpdate {
    pub url: String,
    pub client_id: String,
    pub username: String,
    pub password: String,
    pub keep_alive: String,
    pub clean_session: bool,
    pub last_will_topic: String,
    pub last_will_message: String,
    pub last_will_qos: MqttQos,
    pub last_will_retain: bool,
    pub publish_topic: String,
    pub publish_message: String,
    pub publish_qos: MqttQos,
    pub publish_retain: bool,
    pub subscriptions: Vec<MqttSubscriptionUpdate>,
}

impl std::fmt::Debug for MqttRequestUpdate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MqttRequestUpdate")
            .field("url", &self.url)
            .field("client_id", &self.client_id)
            .field("username", &self.username)
            .field("keep_alive", &self.keep_alive)
            .field("clean_session", &self.clean_session)
            .field("last_will_topic", &self.last_will_topic)
            .field("last_will_message", &self.last_will_message)
            .field("last_will_qos", &self.last_will_qos)
            .field("last_will_retain", &self.last_will_retain)
            .field("publish_topic", &self.publish_topic)
            .field("publish_message", &self.publish_message)
            .field("publish_qos", &self.publish_qos)
            .field("publish_retain", &self.publish_retain)
            .field("subscriptions", &self.subscriptions)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum GuiIntent {
    CatalogNotes(crate::gui::catalog_notes::Command),
    ServiceProfiles {
        operation: uuid::Uuid,
        workspace: rustman_application::domain::WorkspaceId,
        kind: rustman_application::simulator::SimulatorKind,
        replacement: Option<rustman_application::simulators::profiles::SavedServiceProfiles>,
    },
    ServiceEventPresets {
        operation: uuid::Uuid,
        workspace: rustman_application::domain::WorkspaceId,
        kind: rustman_application::simulator::SimulatorKind,
        replacement: Option<rustman_application::simulators::event_presets::SavedEventPresets>,
    },
    ResponseCaptures(crate::gui::response_captures::Command),
    ExternalImport(crate::gui::external_import::Command),
    PreviewCatalogDelete { operation: uuid::Uuid, workspace: rustman_application::domain::WorkspaceId, item: rustman_application::domain::catalog::Member },
    ApplyCatalogDelete { operation: uuid::Uuid },
    CancelCatalogDelete { operation: uuid::Uuid },
    PreviewResponseVariable { operation: uuid::Uuid, workspace: rustman_application::domain::WorkspaceId, destination: rustman_application::response_variables::VariableDestination, variable: rustman_application::response_variables::CapturedVariable },
    ApplyResponseVariable { operation: uuid::Uuid, plan: std::sync::Arc<rustman_application::response_variables::VariableAssignmentPlan> },
    HttpDefaults {
        operation: uuid::Uuid,
        workspace: rustman_application::domain::WorkspaceId,
        request: Option<rustman_application::domain::RequestId>,
        replacement: Option<rustman_application::http_defaults::StoredHttpDefaults>,
    },
    OperationExamples {
        operation: uuid::Uuid,
        workspace: rustman_application::domain::WorkspaceId,
        request: rustman_application::domain::RequestId,
        replacement: Option<rustman_application::payload_examples::PayloadExamples<rustman_application::payload_examples::OperationPayload>>,
    },
    PayloadExamples {
        operation: uuid::Uuid,
        workspace: rustman_application::domain::WorkspaceId,
        request: rustman_application::domain::RequestId,
        replacement: Option<rustman_application::payload_examples::PayloadExamples>,
    },
    CommitStandaloneRequest {
        operation: uuid::Uuid,
        request_id: Option<String>,
        definition: Box<rustman_application::domain::request::RequestDefinition>,
    },
    PreviewDiagnostics,
    ExportDiagnostics { snapshot: rustman_application::diagnostics::DiagnosticSnapshot, path: std::path::PathBuf },
    SetSocketIoPayload {
        request_id: String,
        update: Box<SocketIoRequestUpdate>,
        request_ack: bool,
        encoding: rustman_application::payloads::PayloadEncoding,
        attachments: Vec<rustman_application::domain::request::BinaryAttachment>,
    },
    SetMqttPayload {
        request_id: String,
        update: Box<MqttRequestUpdate>,
        encoding: rustman_application::payloads::PayloadEncoding,
    },
    InspectHttpSession {
        id: uuid::Uuid,
        request_id: String,
        variables: Vec<KeyValueItem>,
        action: rustman_application::http_session::CookieAction,
    },
    Workspace(crate::gui::workspaces::WorkspaceCommand),
    WorkspaceBackup(crate::gui::workspace_backup::BackupCommand),
    CreateGrpcRequest {
        name: String,
        draft: Box<rustman_application::domain::request::GrpcDefinition>,
    },
    SetGrpcRequest {
        request_id: String,
        name: String,
        draft: Box<rustman_application::domain::request::GrpcDefinition>,
    },
    SaveGrpcRequest {
        request_id: Option<String>,
        name: String,
        draft: Box<rustman_application::domain::request::GrpcDefinition>,
    },
    PrepareNetworkSecurity {
        request: crate::gui::security::SecurityPreparation,
        reply: crate::gui::security::SecurityReply,
    },
    SetNetworkSecurity {
        request_id: String,
        settings: rustman_application::domain::authentication::HttpSecurity,
    },
    SaveTlsProfile {
        profile: rustman_application::domain::tls::TlsProfile,
    },
    ValidateTlsProfile {
        profile: rustman_application::domain::tls::TlsProfile,
    },
    DeleteTlsProfile {
        id: rustman_application::domain::TlsProfileId,
    },
    SetRequestTlsProfile {
        request_id: String,
        selection: Option<rustman_application::domain::tls::TlsProfileRef>,
    },
    LoadRunnerProfile {
        id: rustman_application::domain::RunProfileId,
    },
    SaveRunnerProfile {
        profile: rustman_application::runner::RunProfile,
        expected: Option<rustman_application::records::RecordRevision>,
    },
    DeleteRunnerProfile {
        id: rustman_application::domain::RunProfileId,
        expected: Option<rustman_application::records::RecordRevision>,
    },
    LoadRunnerReports,
    LoadScenarios,
    ReviewScenario { profile: rustman_application::domain::scenario::ScenarioProfile },
    PreviewScenarioImport { path: std::path::PathBuf },
    ExportScenarioBundle { id: rustman_application::domain::RunProfileId, path: std::path::PathBuf },
    SaveScenario {
        profile: rustman_application::domain::scenario::ScenarioProfile,
        expected: Option<rustman_application::records::RecordRevision>,
    },
    DeleteScenario {
        id: rustman_application::domain::RunProfileId,
        expected: Option<rustman_application::records::RecordRevision>,
    },
    StartScenario {
        write_review: Option<Box<rustman_application::domain::scenario::ScenarioProfile>>,
        id: rustman_application::domain::RunProfileId,
        inputs: rustman_application::runner::inputs::RuntimeInputs,
        prompt_inputs: bool,
    },
    LoadScenarioReport,
    LoadScenarioReports,
    LoadScenarioResult { id: rustman_application::domain::ExecutionId },
    ExportRunnerReport {
        run_id: String,
        path: PathBuf,
    },
    LoadRunner {
        collection_id: String,
    },
    StartRunner {
        prompt_inputs: bool,
        fixtures: Vec<rustman_application::domain::runner::WorkflowFixture>,
        inputs: rustman_application::runner::inputs::RuntimeInputs,
        rules: Vec<rustman_application::domain::runner_rules::RequestRules>,
        collection_id: String,
        request_ids: Vec<String>,
        environment_id: Option<String>,
        options: rustman_application::runner::RunOptions,
    },
    SetWorkspaceNetwork {
        settings: rustman_application::domain::catalog::WorkspaceNetworkSettings,
    },
    SetGraphqlOperationTimeout {
        request_id: String,
        timeout_ms: u64,
    },
    SetSocketIoNamespaceAuth {
        request_id: String,
        input: String,
    },
    SetGraphqlConnectionInit {
        request_id: String,
        input: String,
    },
    // Navigation
    SelectCollection {
        collection_id: String,
    },
    SelectRequest {
        request_id: String,
    },

    // Editing
    CreateCollection {
        parent_id: Option<String>,
    },
    CreateRequest,
    CreateWebSocketRequest,
    CreateGraphqlRequest,
    CreateGraphqlRequestWithDraft {
        update: Box<GraphqlRequestUpdate>,
    },
    CreateSseRequestWithUrl {
        url: String,
    },
    CreateSocketIoRequestWithUrl {
        url: String,
    },
    CreateMqttRequestWithUrl {
        url: String,
    },
    CreateSocketRequest {
        udp: bool,
        draft: Box<rustman_application::sockets::SocketDraft>,
    },
    SaveSerialRequest {
        request_id: Option<String>,
        name: String,
        draft: Box<rustman_application::domain::request::SerialDraft>,
    },
    SaveCoapRequest {
        request_id: Option<String>,
        name: String,
        draft: Box<rustman_application::domain::request::CoapDefinition>,
    },
    SaveNatsRequest {
        operation: uuid::Uuid,
        request_id: Option<String>,
        name: String,
        draft: Box<rustman_application::domain::request::NatsDefinition>,
    },
    SaveRedisRequest {
        operation: uuid::Uuid,
        request_id: Option<String>,
        name: String,
        draft: Box<rustman_application::domain::request::RedisDefinition>,
    },
    SetSocketRequest {
        request_id: String,
        udp: bool,
        draft: Box<rustman_application::sockets::SocketDraft>,
    },
    CloseRequestTab {
        request_id: String,
    },
    DiscardAndCloseRequestTab {
        request_id: String,
    },
    RenameCollection {
        collection_id: String,
        name: String,
    },
    PreviewSavedItemMove { operation: uuid::Uuid, movement: SavedItemMove },
    MoveSavedItemReviewed { movement: SavedItemMove, revision: rustman_application::records::RecordRevision },
    DuplicateCollection {
        collection_id: String,
    },
    RenameRequest {
        request_id: String,
        name: String,
    },
    DuplicateRequest {
        request_id: String,
    },
    SetRequestName {
        request_id: String,
        name: String,
    },
    SetRequestUrl {
        request_id: String,
        url: String,
    },
    SetRequestMethod {
        request_id: String,
        method: String,
    },
    SetAuthoredRequestRows {
        request_id: String,
        table: rustman_application::requests::RequestTable,
        rows: Vec<rustman_application::requests::AuthoredRow>,
    },
    SetAuthoredGraphqlRequest {
        request_id: String,
        update: Box<GraphqlRequestUpdate>,
        headers: Vec<rustman_application::requests::AuthoredRow>,
    },
    SetRequestVariables {
        request_id: String,
        variables: Vec<KeyValueItem>,
    },
    SetRequestBody {
        request_id: String,
        body: RequestBodyItem,
    },
    ConfigureOAuth {
        request_id: String,
        config: rustman_application::domain::authentication::OAuthConfig,
        secret: rustman_application::domain::request::SecretInput,
    },
    RefreshOAuth {
        request_id: String,
    },
    AcquireOAuth {
        request_id: String,
    },
    ConfigureApiKey {
        request_id: String,
        config: rustman_application::domain::authentication::ApiKeyAuth,
        value: rustman_application::domain::request::SecretInput,
    },
    ClearAuthenticationSession,
    ClearSessionCredential {
        id: rustman_application::domain::CredentialId,
    },
    SetRequestAuth {
        request_id: String,
        auth: AuthorizationItem,
    },
    SetRequestPreRequestScript {
        request_id: String,
        script: String,
    },
    SetRequestPostRequestScript {
        request_id: String,
        script: String,
    },
    SetSseRequest {
        request_id: String,
        update: SseRequestUpdate,
    },
    SetSseOptions {
        request_id: String,
        options: rustman_application::domain::request::SseOptions,
    },
    SetSocketIoRequest {
        request_id: String,
        update: Box<SocketIoRequestUpdate>,
    },
    SetMqttRequest {
        request_id: String,
        update: Box<MqttRequestUpdate>,
    },
    SetRequestSetting {
        request_id: String,
        setting: RequestSettingUpdate,
    },
    SetWsCapturedPayload {
        request_id: String,
        payload: rustman_application::captured_payload::CapturedPayload,
    },
    SetWsPayload {
        request_id: String,
        payload: rustman_application::domain::request::WebSocketPayload,
        encoding: rustman_application::domain::request::PayloadEncoding,
    },
    SendWsMessage {
        request_id: String,
        message_type: String,
        content: String,
    },
    ClearWsMessages {
        request_id: String,
    },
    CreateEnvironment {
        name: String,
    },
    LoadEnvironmentEditor {
        operation: uuid::Uuid,
        workspace: rustman_application::domain::WorkspaceId,
        environment: rustman_application::domain::EnvironmentId,
    },
    SaveEnvironmentEditor {
        operation: uuid::Uuid,
        draft: Box<rustman_application::environment::editor::EnvironmentDraft>,
    },
    RenameEnvironment {
        environment_id: String,
        name: String,
    },
    DeleteEnvironment {
        environment_id: String,
    },
    SelectEnvironment {
        environment_id: String,
    },
    CreateEnvironmentKey {
        environment_id: String,
    },
    RenameEnvironmentKey {
        key_id: String,
        key: String,
    },
    SetEnvironmentValue {
        key_id: String,
        value: String,
    },
    DeleteEnvironmentKey {
        key_id: String,
    },

    // Local request history
    BrowseHistory {
        filter: rustman_application::history::HistoryFilter,
        after: Option<rustman_application::records::SummaryCursor>,
    },
    InspectHistory { operation: uuid::Uuid, history_id: String },
    ReuseHistory { operation: uuid::Uuid, workspace: rustman_application::domain::WorkspaceId, history_id: rustman_application::domain::ExecutionId, revision: rustman_application::records::RecordRevision },
    ToggleHistoryStar {
        history_id: String,
    },
    PrepareHistoryDelete { operation: uuid::Uuid, workspace: rustman_application::domain::WorkspaceId, scope: rustman_application::history::HistoryDeleteScope, include_starred: bool },
    ConfirmHistoryDelete { operation: uuid::Uuid },
    ReconcileHistoryDelete { operation: uuid::Uuid },
    CancelHistoryDelete { operation: uuid::Uuid },

    // Import and export
    ExportWorkflowBundle {
        id: rustman_application::domain::RunProfileId,
        path: PathBuf,
        include_credentials: bool,
    },
    PreviewWorkflowBundle {
        path: PathBuf,
        as_copies: bool,
    },
    ExportNativeCollections {
        path: PathBuf,
        include_credentials: bool,
    },
    PrepareCollectionExport {
        scope: rustman_application::exchange::CollectionExportScope,
        include_credentials: bool,
    },
    WriteCollectionExport { preview_id: uuid::Uuid, path: PathBuf },
    DiscardCollectionExport { preview_id: uuid::Uuid },
    PreviewNativeCollections {
        path: PathBuf,
        as_copies: bool,
    },
    ApplyNativeCollections {
        preview_id: uuid::Uuid,
    },
    DiscardNativeCollections {
        preview_id: uuid::Uuid,
    },
    ExportRequest {
        request_id: String,
        format: RequestExportFormat,
        variables: Vec<KeyValueItem>,
    },
    GenerateRequestCode {
        request_id: String,
        format: RequestExportFormat,
        variables: Vec<KeyValueItem>,
    },
    ExportRequestToFile {
        request_id: String,
        format: RequestExportFormat,
        path: PathBuf,
        variables: Vec<KeyValueItem>,
    },

    // Execution
    SendRequest {
        request_id: String,
        variables: Vec<KeyValueItem>,
        websocket_protocols: Vec<String>,
    },
    ClearRequestResponse {
        request_id: String,
    },
    // File and sync actions
    PreviewNativeMigration,
    ReloadFromDisk,
    SaveRequest {
        request_id: String,
    },
    SaveAll,
    SaveGuiSession {
        session: Box<crate::gui::session::GuiSessionData>,
        acknowledge: bool,
        generation: u64,
    },
    ForceQuit,

    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestSettingUpdate {
    UseConfigProxy(bool),
    AllowRedirects(bool),
    TimeoutMs(u32),
    StoreReceivedCookies(bool),
    PrettyPrintResponseContent(bool),
    AcceptInvalidCerts(bool),
    AcceptInvalidHostnames(bool),
}
