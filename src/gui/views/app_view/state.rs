use crate::gui::i18n::LocalizedOption;
use std::collections::{HashMap, HashSet, VecDeque};

use gpui_kit::{Entity, ScrollHandle};
use gpui_kit::component::{
    input::{InputState, TextareaState},
    select::{SearchableVec, SelectState},
};

use super::view_state::ViewResponse;
use crate::gui::protocol::{ConnectionState, NetworkSessions, SessionId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum AppModule {
    #[default]
    Rest = 0,
    Graphql = 1,
    Realtime = 2,
    Industrial = 3,
    Settings = 4,
    NetworkServices = 5,
    Grpc = 6,
    IndustrialServices = 7,
}

impl AppModule {
    pub(super) fn from_index(ix: usize) -> Option<Self> {
        match ix {
            0 => Some(Self::Rest),
            1 => Some(Self::Graphql),
            2 => Some(Self::Realtime),
            3 => Some(Self::Industrial),
            4 => Some(Self::Settings),
            5 => Some(Self::NetworkServices),
            6 => Some(Self::Grpc),
            7 => Some(Self::IndustrialServices),
            _ => None,
        }
    }

    pub(super) fn from_persisted_index(index: usize, local_services_category: usize) -> Self {
        if index == 5 && local_services_category == 1 {
            Self::IndustrialServices
        } else {
            Self::from_index(index).unwrap_or_default()
        }
    }
}

pub(super) use crate::gui::industrial::navigation::IndustrialMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum IndustrialOperationMode {
    #[default]
    Read = 0,
    Write = 1,
}

impl IndustrialOperationMode {
    pub(super) fn from_index(index: usize) -> Self {
        if index == 1 {
            Self::Write
        } else {
            Self::Read
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum RightSidebarTab {
    #[default]
    Collections = 0,
    History = 1,
    Env = 2,
}

impl RightSidebarTab {
    pub(super) fn from_index(ix: usize) -> Option<Self> {
        match ix {
            0 => Some(Self::Collections),
            1 => Some(Self::History),
            2 => Some(Self::Env),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GuiImportSource {
    PostmanCollection,
    OpenApi,
    Har,
    Curl,
    PostmanEnvironment,
}

impl GuiImportSource {
    pub(super) fn prompt(self) -> &'static str {
        match self {
            Self::PostmanCollection => "Import Postman collection",
            Self::OpenApi => "Import OpenAPI specification",
            Self::Har => "Import HAR requests",
            Self::Curl => "Import cURL file or folder",
            Self::PostmanEnvironment => "Import Postman environment",
        }
    }

    pub(super) fn allows_directories(self) -> bool {
        self == Self::Curl
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum RequestPaneTab {
    #[default]
    Parameters = 0,
    Body = 1,
    Headers = 2,
    Authorization = 3,
    PreRequest = 4,
    PostRequest = 5,
    Variables = 6,
}

impl RequestPaneTab {
    pub(super) fn from_index(ix: usize) -> Self {
        match ix {
            0 => Self::Parameters,
            1 => Self::Body,
            2 => Self::Headers,
            3 => Self::Authorization,
            4 => Self::PreRequest,
            5 => Self::PostRequest,
            6 => Self::Variables,
            _ => Self::Parameters,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum GraphqlResponsePaneTab {
    #[default]
    Json = 0,
    Raw = 1,
    Headers = 2,
}

impl GraphqlResponsePaneTab {
    pub(super) fn from_index(ix: usize) -> Self {
        match ix {
            0 => Self::Json,
            1 => Self::Raw,
            2 => Self::Headers,
            _ => Self::Json,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum RestResponsePaneTab {
    #[default]
    Json = 0,
    Raw = 1,
    Headers = 2,
    TestResults = 3,
    Cookies = 4,
    Console = 5,
}

impl RestResponsePaneTab {
    pub(super) fn from_index(ix: usize) -> Self {
        match ix {
            0 => Self::Json,
            1 => Self::Raw,
            2 => Self::Headers,
            3 => Self::TestResults,
            4 => Self::Cookies,
            5 => Self::Console,
            _ => Self::Json,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum GraphqlTab {
    #[default]
    Query = 0,
    Variables = 1,
    Headers = 2,
    Authorization = 3,
}

impl GraphqlTab {
    pub(super) fn from_index(ix: usize) -> Self {
        match ix {
            0 => Self::Query,
            1 => Self::Variables,
            2 => Self::Headers,
            3 => Self::Authorization,
            _ => Self::Query,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) enum RealtimeMode {
    #[default]
    WebSocket = 0,
    Sse = 1,
    SocketIo = 2,
    Mqtt = 3,
    Tcp = 4,
    Udp = 5,
    Coap = 6,
    Serial = 7,
    Nats = 8,
    Redis = 9,
}

impl RealtimeMode {
    pub(super) fn from_index(ix: usize) -> Self {
        match ix {
            0 => Self::WebSocket,
            1 => Self::Sse,
            2 => Self::SocketIo,
            3 => Self::Mqtt,
            4 => Self::Tcp,
            5 => Self::Udp,
            6 => Self::Coap,
            7 => Self::Serial,
            8 => Self::Nats,
            9 => Self::Redis,
            _ => Self::WebSocket,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::WebSocket => "WebSocket",
            Self::Sse => "SSE",
            Self::SocketIo => "Socket.IO",
            Self::Mqtt => "MQTT",
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
            Self::Coap => "CoAP",
            Self::Serial => "Serial",
            Self::Nats => "NATS",
            Self::Redis => "Redis",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum RealtimeTab {
    #[default]
    Messages = 0,
    History = 1,
}

impl RealtimeTab {
    pub(super) fn from_index(ix: usize) -> Self {
        match ix {
            0 => Self::Messages,
            1 => Self::History,
            _ => Self::Messages,
        }
    }
}

pub(super) struct ProtocolState {
    pub(super) security_preparations: HashMap<SessionId, rustman_application::domain::ExecutionId>,
    pub(super) sessions: NetworkSessions,
    pub(super) graphql_session_id: SessionId,
    pub(super) graphql_session_sequence: u64,
    pub(super) sse_session_id: SessionId,
    pub(super) socketio_session_id: SessionId,
    pub(super) mqtt_session_id: SessionId,
}

#[derive(Clone)]
pub(super) enum RestTabAction {
    Rename {
        request_id: String,
        current_name: String,
    },
}

#[derive(Clone, Copy)]
pub(super) enum RestRequestSettingKind {
    UseProxy,
    AllowRedirects,
    StoreCookies,
    PrettyResponse,
    AcceptInvalidCerts,
    AcceptInvalidHostnames,
}

pub(super) struct KeyValueEditorState {
    pub(super) rows: Vec<KeyValueEditorRow>,
}

pub(super) struct KeyValueEditorRow {
    pub(super) key_input: Entity<TextareaState>,
    pub(super) value_input: Entity<TextareaState>,
    pub(super) description_input: Entity<TextareaState>,
    pub(super) enabled: bool,
}

pub(super) struct WebSocketProtocolEditorState {
    pub(super) rows: Vec<WebSocketProtocolEditorRow>,
}

pub(super) struct WebSocketProtocolEditorRow {
    pub(super) input: Entity<InputState>,
    pub(super) enabled: bool,
}

#[derive(Clone, Copy)]
pub(super) enum KeyValueKind {
    Params,
    Headers,
    BodyForm,
    Variables,
    GraphqlHeaders,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GraphqlOperationKind {
    Query,
    Mutation,
    Subscription,
}

impl GraphqlOperationKind {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Query => "Query",
            Self::Mutation => "Mutation",
            Self::Subscription => "Subscription",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GraphqlOperation {
    pub(super) kind: GraphqlOperationKind,
    pub(super) name: Option<String>,
}

impl GraphqlOperation {
    pub(super) fn label(&self) -> String {
        format!(
            "{} - {}",
            self.kind.label(),
            self.name.as_deref().unwrap_or("Anonymous")
        )
    }
}

#[derive(Clone)]
pub(super) enum GraphqlTabAction {
    Rename { index: usize, current_name: String },
}

#[derive(Clone, Default)]
pub(super) struct GraphqlDraftRuntime {
    pub(super) auth_password: String,
    pub(super) auth_token: String,
    pub(super) response: ViewResponse,
    pub(super) schema: Option<serde_json::Value>,
    pub(super) subscription_logs: VecDeque<RealtimeLogEntry>,
}

#[derive(Clone)]
pub(super) struct LocalServiceLogEntry {
    pub(super) time: String,
    pub(super) service: String,
    pub(super) direction: String,
    pub(super) summary: String,
}

#[derive(Clone)]
pub(super) struct IndustrialLogEntry {
    pub(super) time: String,
    pub(super) source: String,
    pub(super) message: String,
    pub(super) detail: Option<String>,
}

pub(super) struct SseState {
    pub(super) connection_state: ConnectionState,
    pub(super) logs: VecDeque<RealtimeLogEntry>,
    pub(super) log_scroll: ScrollHandle,
    pub(super) log_auto_scroll: bool,
}

pub(super) struct SocketIoState {
    pub(super) connection_state: ConnectionState,
    pub(super) logs: VecDeque<super::realtime::payload_log::PayloadLogEntry>,
    pub(super) log_scroll: ScrollHandle,
    pub(super) log_auto_scroll: bool,
    pub(super) message_type_select: Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(super) clear_input_on_send: bool,
    pub(super) message_soft_wrap: bool,
}

pub(super) struct MqttState {
    pub(super) topics: rustman_application::mqtt::topics::ObservedTopics,
    pub(super) topics_request: Option<String>,
    pub(super) connection_generation: u64,
    pub(super) workflow: rustman_application::mqtt::MqttWorkflow,
    pub(super) connection_state: ConnectionState,
    pub(super) log_tab_index: usize,
    pub(super) logs: VecDeque<super::realtime::payload_log::PayloadLogEntry>,
    pub(super) log_scroll: ScrollHandle,
    pub(super) log_auto_scroll: bool,
    pub(super) message_type_select: Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(super) clear_input_on_send: bool,
    pub(super) message_soft_wrap: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RealtimeLogKind {
    Graphql,
    Sse,
    SocketIo,
    Mqtt,
}

#[derive(Clone, Copy)]
pub(super) enum RealtimeLogTarget {
    Socket(bool, usize),
    WebSocket(usize),
    Graphql(usize),
    Sse(usize),
    SocketIo(usize),
    Mqtt(usize),
}

#[derive(Clone)]
pub(super) struct RealtimeLogEntry {
    pub(super) time: String,
    pub(super) source: String,
    pub(super) message: String,
    pub(super) destination: Option<String>,
    pub(super) expanded: bool,
}

pub(super) struct RightPanelState {
    pub(super) history_browser: HistoryBrowser,
    pub(super) collections_scroll: ScrollHandle,
    pub(super) tab: RightSidebarTab,
    pub(super) collapsed_collection_ids: HashSet<String>,
    pub(super) collections_panel_action: Option<CollectionsPanelAction>,
    pub(super) collections_panel_action_input: Entity<InputState>,
    pub(super) environment_panel_action: Option<EnvironmentPanelAction>,
    pub(super) environment_panel_action_input: Entity<InputState>,
    pub(super) collections_search_input: Entity<InputState>,
    pub(super) history_search_input: Entity<InputState>,
    pub(super) history_starred_only: bool,
    pub(super) env_search_input: Entity<InputState>,
}

#[derive(Default)]
pub(super) struct HistoryBrowser {
    pub deletion: Option<Entity<super::history_deletion::HistoryDeleteReview>>,
    pub inspection: Option<Entity<super::history_inspection::HistoryInspection>>,
    pub filter: rustman_application::history::HistoryFilter,
    pub after: Option<rustman_application::records::SummaryCursor>,
    pub previous: Vec<Option<rustman_application::records::SummaryCursor>>,
    pub page: rustman_application::history::HistoryPage,
    pub error: Option<String>,
    pub pending: bool,
}

#[derive(Clone)]
pub(super) enum CollectionsPanelAction {
    RenameCollection {
        collection_id: String,
    },
    RenameRequest {
        request_id: String,
    },
}

#[derive(Clone)]
pub(super) enum EnvironmentPanelAction {
    CreateEnvironment,
    RenameEnvironment {
        environment_id: String,
        current_name: String,
    },
    ConfirmDeleteEnvironment {
        environment_id: String,
        current_name: String,
    },
    RenameKey {
        key_id: String,
        current_key: String,
    },
    SetValue {
        key_id: String,
        current_key: String,
        current_value: String,
    },
    ConfirmDeleteKey {
        key_id: String,
        current_key: String,
    },
}

pub(super) struct SettingsState {
    pub(super) language: crate::gui::session::Language,
    pub(super) theme_background_select: Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(super) accent_select: Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(super) expand_navigation: bool,
    pub(super) sidebar_on_left: bool,
}
