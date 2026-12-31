use crate::gui::export::RequestExportFormat;
use crate::gui::snapshot::GuiSnapshot;
use tokio::sync::mpsc;

mod delivery;
pub(crate) use delivery::{next_update_batch, EventTurnBudget};

pub(crate) const GUI_UPDATE_CAPACITY: usize = 8;
pub(crate) type GuiUpdateSender = mpsc::Sender<GuiUpdate>;
pub(crate) type GuiUpdateReceiver = mpsc::Receiver<GuiUpdate>;

pub(crate) fn update_channel() -> (GuiUpdateSender, GuiUpdateReceiver) {
    mpsc::channel(GUI_UPDATE_CAPACITY)
}

#[derive(Debug, Clone)]
pub enum FeedbackSeverity { Info, Success, Warning, Error }

#[derive(Debug, Clone)]
pub struct ActionFeedback {
    pub message: String,
    pub severity: FeedbackSeverity,
    pub request_id: Option<String>,
}

impl ActionFeedback {
    pub fn error(message: impl Into<String>) -> Self {
        Self { message: message.into(), severity: FeedbackSeverity::Error, request_id: None }
    }
}

#[derive(Debug, Clone)]
pub enum GuiUpdate {
    CatalogNotes(crate::gui::catalog_notes::Update),
    ServiceProfiles { operation: uuid::Uuid, result: Result<rustman_application::simulators::profiles::SavedServiceProfiles, String> },
    ServiceEventPresets { operation: uuid::Uuid, result: Result<rustman_application::simulators::event_presets::SavedEventPresets, String> },
    ResponseCaptures(crate::gui::response_captures::Update),
    HistoryDeleteReview { operation: uuid::Uuid, result: Result<(rustman_application::history::HistoryDeleteSummary, bool), String> },
    HistoryDeleteResult { operation: uuid::Uuid, result: Result<rustman_application::history::HistoryDeleteResolution, String> },
    HistoryReused { operation: uuid::Uuid, result: Result<String, String> },
    HistoryDetail { operation: uuid::Uuid, result: Result<std::sync::Arc<rustman_application::catalog::Versioned<rustman_application::domain::history::HistoryEntry>>, String> },
    HistoryPage {
        filter: rustman_application::history::HistoryFilter,
        after: Option<rustman_application::records::SummaryCursor>,
        result: Result<rustman_application::history::HistoryPage, String>,
    },
    ExternalImport(crate::gui::external_import::Update),
    CatalogItemChanged { item: rustman_application::domain::catalog::Member },
    CatalogDeletePreview { operation: uuid::Uuid, result: Result<rustman_application::desktop_workspace::CatalogDeleteSummary, String> },
    CatalogDeleted { operation: uuid::Uuid, result: Result<rustman_application::desktop_workspace::CatalogDeleteSummary, String> },
    EnvironmentEditor { operation: uuid::Uuid, result: Result<rustman_application::environment::editor::EnvironmentDraft, String> },
    Feedback(ActionFeedback),
    ResponseVariablePreview { operation: uuid::Uuid, result: Result<std::sync::Arc<rustman_application::response_variables::VariableAssignmentPlan>, String> },
    ResponseVariableApplied { operation: uuid::Uuid, result: Result<(), String> },
    SavedItemMovePreview { operation: uuid::Uuid, movement: crate::gui::intent::SavedItemMove, result: Result<rustman_application::http_defaults::HttpDefaultsMovePreview, String> },
    HttpDefaults { operation: uuid::Uuid, result: Result<(rustman_application::http_defaults::StoredHttpDefaults, Option<Result<rustman_application::http_defaults::DefaultsSources, String>>), String> },
    OperationExamples { operation: uuid::Uuid, result: Result<rustman_application::payload_examples::PayloadExamples<rustman_application::payload_examples::OperationPayload>, String> },
    PayloadExamples { operation: uuid::Uuid, result: Result<rustman_application::payload_examples::PayloadExamples, String> },
    CollectionExportPreview { preview_id: uuid::Uuid, preview: rustman_application::exchange::ExchangePreview },
    StandaloneRequestSaved {
        operation: uuid::Uuid,
        request_id: Option<String>,
        error: Option<String>,
    },
    StandaloneDraftUpdated {
        operation: uuid::Uuid,
        request_id: Option<String>,
        error: Option<String>,
    },
    DiagnosticPreview { snapshot: rustman_application::diagnostics::DiagnosticSnapshot },
    HttpSessionInspection { id: uuid::Uuid, snapshot: Box<rustman_application::http_session::HttpSessionInspection> },
    Workspace(crate::gui::workspaces::WorkspaceUpdate),
    WorkspaceBackup(crate::gui::workspace_backup::BackupUpdate),
    OAuthBrowser {id:rustman_application::domain::ExecutionId,launch:rustman_application::protocol::oauth::OAuthBrowserLaunch},
    Runner(crate::gui::runner::RunnerUpdate),
    NativeCollectionPreview { preview_id: uuid::Uuid, preview: rustman_application::exchange::ExchangePreview },
    Snapshot(Box<GuiSnapshot>),
    RequestDirty {
        request_id: String,
        is_dirty: bool,
    },
    Toast {
        message: String,
    },
    NativeMigrationPreview {
        content: String,
    },
    GuiSessionSaveCompleted {
        generation: u64,
        saved: bool,
    },
    HostShutdownFailed { message: String },
    ShutdownFailed {
        message: String,
    },
    RequestCodeGenerated {
        request_id: String,
        format: RequestExportFormat,
        content: String,
    },
    RequestExportGenerated {
        format: RequestExportFormat,
        content: String,
    },
    Quit,
}
