mod authentication;
mod diagnostics;
mod feedback_details;
mod quick_open;
mod variable_authoring;
mod json_navigation;
mod response_variables;
mod payload_examples;
mod http_defaults;
mod input_diagnostics;
#[cfg(all(debug_assertions, target_os = "macos", not(feature = "acceptance")))]
mod background_exercise;
mod stream_tools;
mod point_cell;
mod definition_paste;
mod request_table_exchange;
mod environment_editor;
mod credential_policy;
#[cfg(feature = "acceptance")]
mod performance_probe;
mod response_inspection;
mod response_comparison;
mod response_captures;
mod catalog_notes;
mod response_presentation;
mod schema_lifecycle;
use std::borrow::BorrowMut;
use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use gpui_kit::component::{
    button::{Button, ButtonVariant, ButtonVariants as _},
    h_flex,
    input::{InputState, TextareaState},
    notification::Notification,
    scroll::ScrollableElement,
    select::{SearchableVec, SelectState},
    tab::{Tab, TabBar},
    table::TableState,
    v_flex, ActiveTheme, Icon, IconName, IndexPath, Selectable, Sizable, ThemeMode,
    TITLE_BAR_HEIGHT,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::gui::intent::GuiIntentSender;
use crate::gui::i18n::{tr, LocalizedOption, LocalizedPlaceholder as _};

use rustman_application::simulator::{SimulatorEvent, SimulatorKind, SimulatorProfile};
use rustman_application::simulators::{LocalSimulatorEvents, LocalSimulators};

use crate::gui::industrial::{spawn_industrial_runtime, IndustrialCommand, IndustrialEvent, IndustrialOwner};
use crate::gui::intent::{
    GraphqlRequestUpdate, GuiIntent, MqttRequestUpdate, MqttSubscriptionUpdate,
    RequestSettingUpdate, SocketIoRequestUpdate, SseRequestUpdate,
};
use crate::gui::protocol::{
    endpoint_contains_template, validate_http_endpoint, validate_websocket_endpoint,
    ConnectionState, GraphqlConnectionConfig, MqttConnectionConfig, MqttLastWillConfig, MqttQos,
    NetworkSessionEvents, NetworkSessions, ProtocolCommand, ProtocolConfig, ProtocolEvent,
    ProtocolOperation, SessionId, SocketIoConnectionConfig,
};
use crate::gui::realtime::RealtimeDrafts;
use crate::gui::session::{
    GraphqlDraft, GraphqlHeaderDraft, GuiSessionData, GuiSettingsDraft,
    IndustrialSimulatorProfileDraft, LocalServiceProfileDraft, LocalServicesDraft,
    PersistedRealtimeState, WebSocketProtocolDraft, WorkspaceDraft,
};
use crate::gui::snapshot::{GuiSnapshot, KeyValueItem, RequestBodyItem};
use crate::gui::theme::{apply_accent_color, change_color_mode};
use crate::gui::update::{next_update_batch, EventTurnBudget, GuiUpdate};
use crate::gui::views::app_view::graphql::{
    graphql_auth_kind_from_select_value, graphql_computed_headers, graphql_docs_url,
    graphql_effective_auth_kind, graphql_has_active_manual_authorization_header,
    graphql_headers_bulk_text, graphql_headers_from_bulk_text, graphql_operation_selection_index,
    parse_graphql_operations, GraphqlEditorKind,
};
use crate::gui::views::app_view::rest::request::RestScriptKind;
use crate::gui::views::app_view::rest::request::{
    rest_authorization_docs_url, rest_body_docs_url, rest_bulk_text, rest_docs_url,
    rest_rows_from_bulk_text, rest_script_docs_url,
};
use crate::gui::views::app_view::rest::response::rest_response_docs_url;
use crate::gui::views::app_view::view_state::{
    ViewBody, ViewEnvironment, ViewEnvironmentValue, ViewHistoryItem, ViewRequest, ViewResponse,
    ViewState,
};

mod command_admission;
mod common;
mod input_rows;
mod network_options;
mod network_security;
mod tls_settings;
mod ui_layout;
use ui_layout::{
    centered_content, fill_scroll_viewport, form_action, navigation_list_item,
    labeled_control, WORKSPACE_GAP, PANEL_PADDING, LABEL_GAP,
    connection_action, connection_field, ConnectionWidth,
    rail_button, workspace_menu, TabScrollState, FORM_CONTROL_SIZE, RAIL_WIDTH, TAB_HEIGHT,
};
mod collection_exchange;
mod collection_export;
mod collection_move;
mod catalog_operations;
mod external_import;
mod catalog_navigation;
mod graphql;
mod workspace_backup;
mod workspaces;
mod software_update;
use graphql::workspace::GraphqlState;
mod coap;
mod nats;
mod redis;
mod graphql_actions;
mod graphql_schema;
mod graphql_authoring;
mod grpc;
mod industrial;
mod modbus_transport;
mod opcua_monitor;
mod point_lists;
mod point_list_exchange;
mod acquired_values;
mod batch_write;
mod point_authoring;
mod monitor_group_exchange;
mod bacnet_workspace;
mod iec104_workspace;
mod dlt645_workspace;
mod snmp_workspace;
mod snmp_service;
mod snmp_receiver;
mod snmp_sender;
mod opcua_security;
mod serial;
mod traffic_inspection;
use industrial::workspace::IndustrialState;
mod industrial_actions;
mod local_services;
use local_services::workspace::LocalServicesState;
mod realtime;
use realtime::workspace::RealtimeState;
mod realtime_actions;
mod rest;
use rest::workspace::RestState;
mod rest_actions;
mod right_panel;
mod history;
mod history_inspection;
mod history_reuse;
mod history_deletion;
mod runner;
mod session_actions;
mod settings;
mod shortcut_actions;
mod snapshot_sync;
mod state;
mod industrial_trend;
mod view_state;
use snapshot_sync::{build_key_value_item_editor_rows, select_index_for_value};
use state::*;

const REST_METHODS: [&str; 9] = [
    "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE", "CONNECT",
];
const MQTT_QOS_OPTIONS: [&str; MqttQos::ALL.len()] =
    ["0 - At most once", "1 - At least once", "2 - Exactly once"];
const REALTIME_CONTENT_TYPES: [&str; 2] = ["JSON", "Text"];
const MODBUS_AREAS: [&str; 4] = [
    "Holding Registers",
    "Input Registers",
    "Coils",
    "Discrete Inputs",
];
const OPCUA_DATA_TYPES: [&str; 6] = [
    "Boolean",
    "Int32",
    "UInt64",
    "Double",
    "String",
    "ByteString",
];
const ETHERNET_IP_DATA_TYPES: [&str; 12] = [
    "BOOL", "SINT", "INT", "DINT", "LINT", "USINT", "UINT", "UDINT", "ULINT", "REAL", "LREAL",
    "STRING",
];
const BACNET_OBJECT_TYPES: [&str; 5] = [
    "Analog Value",
    "Binary Value",
    "Integer Value",
    "Character String Value",
    "Device",
];
const BACNET_PROPERTIES: [&str; 8] = [
    "Present Value",
    "Object Name",
    "Description",
    "Units",
    "Object List",
    "Priority Array",
    "Relinquish Default",
    "Status Flags",
];
const BACNET_DATA_TYPES: [&str; 9] = [
    "Real",
    "Enumerated",
    "Signed",
    "Unsigned",
    "Character String",
    "Boolean",
    "Octet String",
    "Double",
    "Null (relinquish)",
];
const SIEMENS_S7_AREAS: [&str; 4] = ["Data Block", "Markers", "Inputs", "Outputs"];
const SIEMENS_S7_DATA_TYPES: [&str; 9] = [
    "Bool", "Byte", "UInt16", "Int16", "UInt32", "Int32", "Float32", "Float64", "Bytes",
];
const SIEMENS_S7_CONNECTION_TYPES: [&str; 3] = ["PG", "OP", "S7 Basic"];
const OMRON_FINS_AREAS: [&str; 6] = [
    "Data Memory",
    "Core I/O",
    "Work",
    "Holding",
    "Auxiliary",
    "Extended",
];
const OMRON_FINS_DATA_TYPES: [&str; 10] = [
    "Bool", "UInt16", "Int16", "UInt32", "Int32", "UInt64", "Int64", "Float32", "Float64", "Bytes",
];
const OMRON_FINS_WORD_ORDERS: [&str; 4] = ["ABCD", "BADC", "CDAB", "DCBA"];
const MITSUBISHI_MC_PROFILES: [&str; 10] = [
    "QnU built-in · Binary 3E",
    "QnU QJ71E71-100 · Binary 4E",
    "QnUDV built-in · Binary 3E",
    "QnUDV QJ71E71-100 · Binary 4E",
    "iQ-F built-in · Binary 3E",
    "iQ-R built-in · Binary 4E",
    "iQ-R RJ71EN71 · Binary 4E",
    "iQ-L built-in · Binary 4E",
    "L CPU built-in · Binary 3E",
    "L CPU LJ71E71-100 · Binary 4E",
];
const MITSUBISHI_MC_DATA_TYPES: [&str; 10] = [
    "Bool", "UInt16", "Int16", "UInt32", "Int32", "UInt64", "Int64", "Float32", "Float64", "Bytes",
];

fn export_file_name(
    request_name: &str,
    format: &crate::gui::export::RequestExportFormat,
) -> String {
    let stem = request_name
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_ascii_lowercase();
    let stem = if stem.is_empty() { "request" } else { &stem };
    let extension = format.extension();
    format!("{stem}.{extension}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StatusBarDisplay {
    Busy,
    Error(String),
    Ready,
}

fn status_bar_display(is_busy: bool, last_error: Option<&str>) -> StatusBarDisplay {
    if is_busy {
        return StatusBarDisplay::Busy;
    }

    match last_error
        .map(str::trim)
        .filter(|message| !message.is_empty())
    {
        Some(message) => StatusBarDisplay::Error(message.to_string()),
        None => StatusBarDisplay::Ready,
    }
}

fn background_theme_mode(value: &str, appearance: WindowAppearance) -> ThemeMode {
    match value {
        "Light" => ThemeMode::Light,
        "Dark" => ThemeMode::Dark,
        _ => appearance.into(),
    }
}

fn protocol_connection_button_label(
    state: ConnectionState,
    connect: &'static str,
    disconnect: &'static str,
    disconnecting: &'static str,
) -> &'static str {
    tr(match state {
        ConnectionState::Connecting => "Cancel",
        ConnectionState::Connected | ConnectionState::Reconnecting => disconnect,
        ConnectionState::Disconnecting => disconnecting,
        ConnectionState::Disconnected => connect,
    })
}

fn protocol_connection_button_state_key(state: ConnectionState) -> usize {
    match state {
        ConnectionState::Disconnected => 0,
        ConnectionState::Connecting => 1,
        ConnectionState::Connected => 2,
        ConnectionState::Reconnecting => 3,
        ConnectionState::Disconnecting => 4,
    }
}

fn markdown_code_block(language: &str, content: &str) -> String {
    let longest_backtick_run = content
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(3.max(longest_backtick_run + 1));
    format!("{fence}{language}\n{content}\n{fence}")
}

fn protocol_connection_action_message(protocol: &str, state: ConnectionState) -> String {
    match state {
        ConnectionState::Connecting => format!("Connecting to {protocol}..."),
        ConnectionState::Connected => format!("Connected to {protocol}"),
        ConnectionState::Reconnecting => format!("Reconnecting to {protocol}..."),
        ConnectionState::Disconnecting => format!("Disconnecting from {protocol}..."),
        ConnectionState::Disconnected => format!("Disconnected from {protocol}"),
    }
}

fn normalized_toast_message(message: &str) -> Option<String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn consume_programmatic_input_change(pending_value: &mut Option<String>, value: &str) -> bool {
    let is_programmatic = pending_value.as_deref() == Some(value);
    *pending_value = None;
    is_programmatic
}

fn mqtt_connection_config_from_drafts(
    drafts: &RealtimeDrafts,
) -> Result<MqttConnectionConfig, String> {
    let keep_alive_secs = if drafts.mqtt_keep_alive.trim().is_empty() {
        60
    } else {
        drafts
            .mqtt_keep_alive
            .trim()
            .parse::<u64>()
            .map_err(|_| "MQTT keep alive must be a positive integer".to_string())?
    };
    if keep_alive_secs == 0 {
        return Err("MQTT keep alive must be greater than zero".to_string());
    }

    let last_will = match (
        drafts.mqtt_last_will_topic.trim(),
        drafts.mqtt_last_will_message.as_bytes(),
    ) {
        ("", []) => None,
        ("", _) => return Err("MQTT Last Will topic cannot be empty".to_string()),
        (topic, payload) => Some(MqttLastWillConfig {
            topic: topic.to_string(),
            payload: payload.to_vec(),
            qos: drafts.mqtt_last_will_qos,
            retain: drafts.mqtt_last_will_retain,
        }),
    };

    Ok(MqttConnectionConfig {
        tls: None,
        url: drafts.mqtt_url.clone(),
        client_id: drafts.mqtt_client_id.clone(),
        username: drafts.mqtt_username.clone(),
        password: drafts.mqtt_password.clone(),
        keep_alive_secs,
        clean_session: drafts.mqtt_clean_session,
        last_will,
    })
}

fn mqtt_qos_from_selected_value(value: Option<&str>) -> MqttQos {
    value
        .and_then(|value| MQTT_QOS_OPTIONS.iter().position(|option| *option == value))
        .and_then(|index| u8::try_from(index).ok())
        .and_then(MqttQos::from_level)
        .unwrap_or_default()
}

fn mqtt_qos_index(qos: MqttQos) -> Option<IndexPath> {
    Some(IndexPath::default().row(usize::from(qos.level())))
}

fn mqtt_publish_topic_template(drafts: &RealtimeDrafts) -> &str {
    drafts
        .mqtt_log_tabs
        .get(drafts.mqtt_active_log)
        .filter(|tab| !crate::gui::realtime::mqtt_log_tab_is_all(tab))
        .map(String::as_str)
        .unwrap_or(&drafts.mqtt_event)
}

fn socketio_connection_config_from_drafts(
    drafts: &RealtimeDrafts,
) -> Result<SocketIoConnectionConfig, String> {
    let token = drafts.socketio_auth_token.trim();
    let auth = match (
        drafts.socketio_auth_enabled,
        drafts.socketio_auth_type.trim(),
    ) {
        (true, "Bearer Token") if token.is_empty() => {
            return Err("Socket.IO bearer token cannot be empty".to_string());
        }
        (true, "Bearer Token") => Some(serde_json::json!({ "token": token })),
        _ => None,
    };

    Ok(SocketIoConnectionConfig {
        security: Default::default(),
        url: drafts.socketio_url.trim().to_string(),
        path: drafts.socketio_path.trim().to_string(),
        auth,
        headers: Vec::new(),
    })
}

fn socketio_payload_from_draft(
    content_type: &str,
    value: &str,
) -> Result<serde_json::Value, String> {
    rustman_application::payloads::socketio_message(
        if matches!(content_type, "Raw" | "Text") { rustman_application::payloads::PayloadEncoding::Text }
        else { rustman_application::payloads::PayloadEncoding::Json }, value)

}

fn parse_graphql_variables(value: &str) -> Result<serde_json::Value, String> {
    if value.trim().is_empty() {
        return Ok(serde_json::Value::Object(Default::default()));
    }
    serde_json::from_str(value).map_err(|error| format!("Invalid GraphQL variables JSON: {error}"))
}

fn safe_code_editor_placeholder(message: &str) -> String {
    let mut lines = message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let Some(first_line) = lines.next() else {
        return String::new();
    };

    if lines.next().is_some() {
        format!("{first_line} ...")
    } else {
        first_line.to_string()
    }
}

fn input_event_submits(event: &gpui_kit::component::input::InputEvent) -> bool {
    matches!(
        event,
        gpui_kit::component::input::InputEvent::PressEnter {
            secondary: false,
            shift: false
        }
    )
}

fn input_event_uses_send_shortcut(event: &gpui_kit::component::input::InputEvent) -> bool {
    matches!(
        event,
        gpui_kit::component::input::InputEvent::PressEnter {
            secondary: true,
            shift: false
        }
    )
}

fn industrial_profile_state(
    draft: &LocalServicesDraft,
) -> (
    std::collections::HashMap<IndustrialMode, Vec<IndustrialSimulatorProfileDraft>>,
    std::collections::HashMap<IndustrialMode, usize>,
) {
    let (persisted_profiles, persisted_active) = draft.normalized_industrial_profiles();
    let mut profiles = std::collections::HashMap::new();
    let mut active = std::collections::HashMap::new();
    for mode in IndustrialMode::SERVICES {
        let mode_profiles = persisted_profiles
            .get(mode.key())
            .cloned()
            .expect("normalized profiles contain every industrial protocol");
        let selected_id = persisted_active.get(mode.key());
        let selected_index = selected_id
            .and_then(|id| mode_profiles.iter().position(|profile| &profile.id == id))
            .unwrap_or(0);
        profiles.insert(mode, mode_profiles);
        active.insert(mode, selected_index);
    }
    (profiles, active)
}

fn active_industrial_profile<'a>(
    profiles: &'a std::collections::HashMap<IndustrialMode, Vec<IndustrialSimulatorProfileDraft>>,
    active: &std::collections::HashMap<IndustrialMode, usize>,
    mode: IndustrialMode,
) -> &'a IndustrialSimulatorProfileDraft {
    let mode_profiles = profiles
        .get(&mode)
        .expect("every industrial protocol has profiles");
    &mode_profiles[active.get(&mode).copied().unwrap_or(0)]
}

pub struct RustmanAppView {
    environment_editor: Option<WeakEntity<environment_editor::EnvironmentEditor>>,
    response_comparison: response_comparison::ComparisonState,
    catalog_notes: Option<WeakEntity<catalog_notes::NotesState>>,
    service_event_composer: Option<WeakEntity<local_services::live_events::EventComposer>>,
    service_profiles: Option<WeakEntity<local_services::profiles::ProfileManager>>,
    response_captures: Option<WeakEntity<response_captures::CaptureState>>,
    payload_examples: Option<WeakEntity<payload_examples::ExamplesState>>,
    http_defaults: Option<WeakEntity<http_defaults::DefaultsState>>,
    catalog_reveal: Option<rustman_application::domain::catalog::Member>,
    external_import: Option<Entity<external_import::ImportState>>,
    catalog_delete: Option<Entity<catalog_operations::DeleteReview>>,
    move_review: Option<(uuid::Uuid, (rustman_application::domain::WorkspaceId, std::path::PathBuf))>,
    response_variable: Option<WeakEntity<response_variables::VariableState>>,
    workspaces: workspaces::WorkspaceViewState,
    backup: workspace_backup::BackupViewState,
    grpc: Entity<grpc::GrpcWorkspace>,
    serial: Entity<serial::SerialWorkspace>,
    coap: Entity<coap::CoapWorkspace>,
    nats: Entity<nats::NatsWorkspace>,
    redis: Entity<redis::RedisWorkspace>,
    runner: Option<runner::RunnerViewState>,
    tx: GuiIntentSender,
    command_admission_blocked: bool,
    snapshot: GuiSnapshot,
    has_applied_snapshot: bool,
    view: ViewState,
    window_handle: AnyWindowHandle,
    notification: Option<Entity<Notification>>,
    notification_generation: u64,
    traffic_redraw: Option<Task<()>>,
    tab_scroll_state: TabScrollState,
    disclosures: ui_layout::Disclosures,
    local_status_error: Option<String>,
    native_migration_preview_available: bool,
    active_module: AppModule,
    rest: RestState,
    graphql: GraphqlState,
    protocol: ProtocolState,
    realtime: RealtimeState,
    industrial: IndustrialState,
    local_services: LocalServicesState,
    right_panel: RightPanelState,
    settings: SettingsState,
    software_update: software_update::SoftwareUpdate,
    session_save_generation: u64,
    shutdown_pending: bool,
    focus_handle: FocusHandle,
}

pub(crate) struct RustmanAppDependencies {
    pub(crate) grpc: rustman_application::grpc::GrpcService,
    pub(crate) coap: rustman_application::coap::CoapService,
    pub(crate) nats: rustman_application::nats::NatsService,
    pub(crate) redis: rustman_application::redis::RedisServices,
    pub(crate) tx: GuiIntentSender,
    pub(crate) rx_update: crate::gui::update::GuiUpdateReceiver,
    pub(crate) network: (NetworkSessions, NetworkSessionEvents),
    pub(crate) local_services: (LocalSimulators, LocalSimulatorEvents),
    pub(crate) persisted_session: GuiSessionData,
    pub(crate) session_load_error: Option<String>,
    pub(crate) session_loaded: bool,
}

fn push_realtime_log(
    logs: &mut VecDeque<RealtimeLogEntry>,
    source: impl Into<String>,
    message: impl Into<String>,
    destination: Option<String>,
) {
    logs.push_back(RealtimeLogEntry {
        time: chrono::Local::now().format("%H:%M:%S").to_string(),
        source: crate::gui::retention::clip_text(source.into()),
        message: crate::gui::retention::clip_text(message.into()),
        destination: destination.map(crate::gui::retention::clip_text),
        expanded: false,
    });
    crate::gui::retention::trim_oldest(
        logs,
        crate::gui::retention::LOG_ROWS,
        crate::gui::retention::LOG_BYTES,
        |row| {
            row.time.len()
                + row.source.len()
                + row.message.len()
                + row.destination.as_ref().map_or(0, String::len)
        },
    );
}

impl RustmanAppView {
    pub fn new(
        dependencies: RustmanAppDependencies,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let RustmanAppDependencies {
            tx,
            mut rx_update,
            network,
            grpc,
            coap,
            nats,
            redis,
            local_services,
            persisted_session,
            session_load_error,
            session_loaded,
        } = dependencies;
        let serial =
            cx.new(|cx| serial::SerialWorkspace::new(network.0.clone(), tx.clone(), _window, cx));
        cx.subscribe(&serial, |this, _, event: &serial::TrafficExport, cx| {
            this.prompt_write_bytes_file(event.bytes.clone(), event.filename.clone(), "Export", "Serial traffic", cx);
        }).detach();
        cx.subscribe(&serial, |this, _, event: &serial::TrafficInspect, cx| {
            this.open_frozen_traffic_inspector("serial", event.0.clone(), cx);
        }).detach();
        let nats = cx.new(|cx| nats::NatsWorkspace::new(nats, tx.clone(), _window, cx));
        nats.update(cx, |view, _| view.prefer(persisted_session.workspace.nats_request_id.clone()));
        let mut nats_selection = persisted_session.workspace.nats_request_id.clone();
        cx.observe(&nats, move |this, editor, cx| {
            let selected = editor.read(cx).request_id().cloned();
            if selected != nats_selection { nats_selection = selected; this.schedule_gui_session_save(cx); }
            cx.notify();
        }).detach();
        cx.subscribe(&nats, |this, _, event: &nats::PayloadExport, cx| {
            this.prompt_write_bytes_file(event.0.clone(), "nats-payload.bin".into(), "Export", "NATS payload", cx);
        }).detach();
        let redis = cx.new(|cx| redis::RedisWorkspace::new(redis, tx.clone(), _window, cx));
        redis.update(cx, |view, _| view.prefer(persisted_session.workspace.redis_request_id.clone()));
        let mut redis_selection = persisted_session.workspace.redis_request_id.clone();
        cx.observe(&redis, move |this, editor, cx| {
            let selected = editor.read(cx).request_id().cloned();
            if selected != redis_selection { redis_selection = selected; this.schedule_gui_session_save(cx); }
            cx.notify();
        }).detach();
        cx.subscribe(&redis, |this, _, event: &redis::ValueExport, cx| {
            this.prompt_write_bytes_file(event.0.clone(), "redis-value.bin".into(), "Export", "Redis value", cx);
        }).detach();
        cx.subscribe_in(&redis, _window, |_, editor, _: &redis::WriteReviewRequested, window, cx| {
            editor.update(cx, |view, cx| view.review_write(window, cx));
        }).detach();
        let coap = cx.new(|cx| coap::CoapWorkspace::new(coap, tx.clone(), _window, cx));
        cx.subscribe(&coap, |this, _, _: &coap::payload::LoadPayload, cx| {
            this.prompt_for_protocol_payload_file(RealtimeMode::Coap, cx);
        }).detach();
        cx.subscribe(&coap, |this, _, event: &coap::response::ResponseExport, cx| {
            this.prompt_write_bytes_file(event.0.clone(), "coap-response.bin".into(), "Export", "CoAP response", cx);
        }).detach();
        serial.update(cx, |view, _| view.prefer(persisted_session.workspace.serial_request_id.clone()));
        coap.update(cx, |view, _| view.prefer(persisted_session.workspace.coap_request_id.clone()));
        let mut serial_selection = persisted_session.workspace.serial_request_id.clone();
        cx.observe(&serial, move |this, editor, cx| {
            let selected = editor.read(cx).request_id().cloned();
            if selected != serial_selection { serial_selection = selected; this.schedule_gui_session_save(cx); }
            cx.notify();
        }).detach();
        let mut coap_selection = persisted_session.workspace.coap_request_id.clone();
        cx.observe(&coap, move |this, editor, cx| {
            let selected = editor.read(cx).request_id().cloned();
            if selected != coap_selection { coap_selection = selected; this.schedule_gui_session_save(cx); }
            cx.notify();
        }).detach();
        let grpc = cx.new(|cx| {
            grpc::GrpcWorkspace::new(
                grpc,
                tx.clone(),
                persisted_session.workspace.grpc_request_id.clone(),
                _window,
                cx,
            )
        });
        cx.subscribe_in(&grpc, _window, |this, _, event, window, cx| match event {
            grpc::WorkspaceEvent::IdentityChanged => {
                if this.active_module == AppModule::Grpc {
                    if let Some(id) = this.grpc.read(cx).request_id().cloned() {
                        if this.snapshot.sidebar.selected_request_id.as_ref() != Some(&id) {
                            this.queue_gui_intent(GuiIntent::SelectRequest { request_id: id }, cx);
                        }
                    }
                }
                this.schedule_gui_session_save(cx);
            }
            grpc::WorkspaceEvent::Security(id) => {
                this.open_network_security(id.clone(), window, cx)
            }
            grpc::WorkspaceEvent::EndpointVariables => {
                this.open_endpoint_variables(variable_authoring::Endpoint::Grpc, window, cx)
            }
            grpc::WorkspaceEvent::Examples => this.open_payload_examples(window, cx),
            grpc::WorkspaceEvent::Copied(message) => this.set_local_toast_message(*message, cx),
        })
        .detach();
        let native_migration_preview_available = session_load_error
            .as_deref()
            .is_some_and(|message| message.contains("migration needs explicit input"));
        let focus_handle = cx.focus_handle();
        focus_handle.focus(_window, cx);

        cx.spawn(async move |this, cx| {
            while let Some(batch) = next_update_batch(&mut rx_update).await {
                let r = this.update(cx, |this, cx| {
                    for update in batch {
                        match update {
                            GuiUpdate::HistoryDeleteReview { operation, result } => this.apply_history_delete_review(operation, result, cx),
                            GuiUpdate::HistoryDeleteResult { operation, result } => this.apply_history_delete_result(operation, result, cx),
                            GuiUpdate::HistoryReused { operation, result } => this.apply_history_reused(operation, result, cx),
                            GuiUpdate::HistoryDetail { operation, result } => this.apply_history_detail(operation, result, cx),
                            GuiUpdate::HistoryPage { filter, after, result } => this.apply_history_page(filter, after, result, cx),
                            GuiUpdate::ResponseVariablePreview { operation, result } => this.apply_response_variable_preview(operation, result, cx),
                            GuiUpdate::ResponseVariableApplied { operation, result } => this.apply_response_variable_result(operation, result, cx),
                            GuiUpdate::CatalogItemChanged { item } => this.reveal_catalog_item(item, cx),
                            GuiUpdate::ExternalImport(update) => this.apply_external_import_update(update, cx),
                            GuiUpdate::CatalogDeletePreview { operation, result } => this.apply_catalog_delete_preview(operation, result, cx),
                            GuiUpdate::CatalogDeleted { operation, result } => this.apply_catalog_deleted(operation, result, cx),
                            GuiUpdate::SavedItemMovePreview { operation, movement, result } => this.apply_saved_item_move_preview(operation, movement, result, cx),
                            GuiUpdate::HttpDefaults { operation, result } => this.apply_http_defaults(operation, result, cx),
                            GuiUpdate::PayloadExamples { operation, result } => this.apply_payload_examples(operation, result, cx),
                            GuiUpdate::CatalogNotes(update) => this.apply_catalog_notes(update, cx),
                            GuiUpdate::ServiceEventPresets { operation, result } => this.apply_service_event_presets(operation, result, cx),
                            GuiUpdate::ServiceProfiles { operation, result } => this.apply_service_profiles(operation, result, cx),
                            GuiUpdate::ResponseCaptures(update) => this.apply_response_captures(update, cx),
                            GuiUpdate::OperationExamples { operation, result } => this.apply_operation_examples(operation, result, cx),
                            GuiUpdate::StandaloneRequestSaved { operation, request_id, error } => {
                                this.nats.update(cx, |view, cx| view.finish_save(operation, request_id.clone(), error.clone(), cx));
                                this.redis.update(cx, |view, cx| view.finish_save(operation, request_id.clone(), error.clone(), cx));
                                this.coap.update(cx, |view, cx| view.finish_save(operation, request_id.clone(), error.clone(), cx));
                                this.serial.update(cx, |view, cx| view.finish_save(operation, request_id, error, cx));
                            }
                            GuiUpdate::StandaloneDraftUpdated { operation, request_id, error } => {
                                this.nats.update(cx, |view, cx| view.finish_draft(operation, request_id.clone(), error.clone(), cx));
                                this.redis.update(cx, |view, cx| view.finish_draft(operation, request_id, error, cx));
                            }
                            GuiUpdate::HttpSessionInspection { id, snapshot } => {
                                this.apply_http_session_inspection(id, *snapshot, cx)
                            }
                            GuiUpdate::Workspace(update) => this.apply_workspace_update(update, cx),
                            GuiUpdate::WorkspaceBackup(update) => {
                                this.apply_workspace_backup_update(update, cx)
                            }
                            GuiUpdate::OAuthBrowser { id, launch } => {
                                if this.tx.oauth_is_pending(id) {
                                    cx.open_url(launch.url());
                                }
                            }
                            GuiUpdate::Runner(update) => this.apply_runner_update(update, cx),
                            GuiUpdate::CollectionExportPreview { preview_id, preview } => {
                                this.open_collection_export_preview(preview_id, preview, cx);
                            }
                            GuiUpdate::NativeCollectionPreview {
                                preview_id,
                                preview,
                            } => {
                                this.open_native_collection_preview(preview_id, preview, cx);
                            }
                            GuiUpdate::Snapshot(s) => {
                                this.invalidate_schema_security(&s, cx);
                                this.snapshot = *s;
                                if !this.command_admission_blocked {
                                    this.apply_snapshot(cx);
                                }
                            }
                            GuiUpdate::RequestDirty {
                                request_id,
                                is_dirty,
                            } => {
                                if let Some(tab) = this
                                    .view
                                    .request_tabs
                                    .iter_mut()
                                    .find(|tab| tab.id == request_id)
                                {
                                    tab.is_dirty = is_dirty;
                                }
                            }
                            GuiUpdate::Toast { message } => {
                                this.set_local_toast_message(message, cx);
                            }
                            GuiUpdate::EnvironmentEditor { operation, result } => this.apply_environment_editor(operation, result, cx),
                            GuiUpdate::Feedback(feedback) => {
                                if matches!(feedback.severity, crate::gui::update::FeedbackSeverity::Error) {
                                    this.pause_update_on_save_error(cx);
                                }
                                this.show_action_feedback(feedback, cx);
                            }
                            GuiUpdate::DiagnosticPreview { snapshot } => this.open_diagnostic_preview(snapshot, cx),
                            GuiUpdate::NativeMigrationPreview { content } => {
                                this.open_native_migration_preview(content, cx);
                            }
                            GuiUpdate::GuiSessionSaveCompleted { generation, saved } => {
                                if this.update_session_saved(generation, saved, cx) {
                                    continue;
                                }
                                if saved && generation == this.session_save_generation {
                                    this.set_local_toast_message("GUI draft saved", cx);
                                }
                            }
                            GuiUpdate::ShutdownFailed { message } => {
                                if this.workspaces.restart {
                                    this.workspace_restart_failed(message, cx);
                                } else {
                                    this.confirm_unsaved_shutdown(message, cx);
                                }
                            }
                            GuiUpdate::RequestCodeGenerated {
                                request_id,
                                format,
                                content,
                            } => {
                                this.open_generated_request_code_dialog(
                                    request_id, format, content, cx,
                                );
                            }
                            GuiUpdate::RequestExportGenerated { format, content } => {
                                let error = rest_actions::copy_generated_request_code(content);
                                let subject = format!(
                                    "{} request export",
                                    rest_actions::request_code_format_label(&format)
                                );
                                this.set_local_toast_message(
                                    rest::clipboard_action_message(&subject, error.as_deref()),
                                    cx,
                                );
                            }
                            GuiUpdate::Quit => {
                                if this.software_update.restarting() {
                                    this.install_after_shutdown(cx);
                                } else if this.workspaces.restart {
                                    crate::gui::relaunch::after_shutdown(cx);
                                } else {
                                    cx.quit();
                                }
                                break;
                            }
                            GuiUpdate::HostShutdownFailed { message } => {
                                this.workspace_restart_failed(message, cx);
                            }
                        }
                    }
                    cx.notify();
                });
                if r.is_err() {
                    break;
                }
                // Small bounded-channel batches must also yield under continuous traffic.
                cx.background_executor()
                    .timer(Duration::from_millis(1))
                    .await;
            }
        })
        .detach();

        let (protocol_sessions, mut protocol_events) = network;
        cx.spawn(async move |this, cx| {
            let mut turn = EventTurnBudget::default();
            while let Some(event) = protocol_events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.apply_protocol_event(event, cx);
                    })
                    .is_err()
                {
                    break;
                }
                if turn.consume() {
                    cx.background_executor()
                        .timer(Duration::from_millis(1))
                        .await;
                }
            }
        })
        .detach();

        let (local_service_controller, mut local_service_events) = local_services;
        cx.spawn(async move |this, cx| {
            let mut turn = EventTurnBudget::default();
            while let Some(event) = local_service_events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.apply_local_service_event(event, cx);
                    })
                    .is_err()
                {
                    break;
                }
                if turn.consume() {
                    cx.background_executor()
                        .timer(Duration::from_millis(1))
                        .await;
                }
            }
        })
        .detach();

        let (industrial_runtime, mut industrial_events) = spawn_industrial_runtime();
        cx.spawn(async move |this, cx| {
            let mut turn = EventTurnBudget::default();
            while let Some(event) = industrial_events.recv_scoped().await {
                if this
                    .update(cx, |this, cx| {
                        this.apply_industrial_event(event, cx);
                    })
                    .is_err()
                {
                    break;
                }
                if turn.consume() {
                    cx.background_executor()
                        .timer(Duration::from_millis(1))
                        .await;
                }
            }
        })
        .detach();

        let initial_theme_mode =
            background_theme_mode(&persisted_session.settings.background, _window.appearance());
        change_color_mode(initial_theme_mode, _window, cx);
        apply_accent_color(&persisted_session.settings.accent, _window, cx);

        let local_services_draft = persisted_session.local_services.clone();
        let (industrial_profiles, active_industrial_profiles) =
            industrial_profile_state(&local_services_draft);

        let view = ViewState::from_snapshot(&GuiSnapshot::default());
        let rest = RestState::new(&view, &persisted_session, _window, cx);
        let graphql = GraphqlState::new(&persisted_session, _window, cx);
        let realtime = RealtimeState::new(&persisted_session, _window, cx);
        let industrial = IndustrialState::new(
            industrial_runtime,
            &persisted_session,
            &industrial_profiles,
            &active_industrial_profiles,
            _window,
            cx,
        );
        let collections_search_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Search", _window, cx));
        let collections_search_handle = collections_search_input.clone();
        cx.subscribe(
            &collections_search_handle,
            |_view, _input, _event: &gpui_kit::component::input::InputEvent, cx| {
                cx.notify();
            },
        )
        .detach();
        let collections_panel_action_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Name", _window, cx));
        let environment_panel_action_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Value", _window, cx));
        Self::bind_panel_action_inputs(&collections_panel_action_input, &environment_panel_action_input, cx);
        let history_search_input = cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Search name or endpoint", _window, cx));
        let history_search_handle = history_search_input.clone();
        cx.subscribe(
            &history_search_handle,
            |view, input, event: &gpui_kit::component::input::InputEvent, cx| {
                if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    view.right_panel.history_browser.filter.search = input.read(cx).value().to_string();
                    view.reset_history_page(cx);
                }
            },
        )
        .detach();
        let env_search_input = cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Search", _window, cx));
        let env_search_handle = env_search_input.clone();
        cx.subscribe(
            &env_search_handle,
            |_view, _input, _event: &gpui_kit::component::input::InputEvent, cx| {
                cx.notify();
            },
        )
        .detach();
        let local_services = LocalServicesState::new(
            local_service_controller,
            local_services_draft,
            industrial_profiles,
            active_industrial_profiles,
            _window,
            cx,
        );
        let theme_background_items = vec!["System", "Light", "Dark"];
        let theme_background_selected = select_index_for_value(
            &theme_background_items,
            &persisted_session.settings.background,
        );
        let theme_background_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(theme_background_items.into_iter().map(LocalizedOption).collect::<Vec<_>>()),
                theme_background_selected.or_else(|| Some(IndexPath::default().row(2))),
                _window,
                cx,
            )
        });
        let accent_items = vec!["Cyan", "Blue", "Green", "Purple"];
        let accent_selected =
            select_index_for_value(&accent_items, &persisted_session.settings.accent);
        let accent_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(accent_items.into_iter().map(LocalizedOption).collect::<Vec<_>>()),
                accent_selected.or_else(|| Some(IndexPath::default().row(0))),
                _window,
                cx,
            )
        });
        let theme_background_handle = theme_background_select.clone();
        cx.subscribe(
            &theme_background_handle,
            move |view,
                  _select: gpui_kit::Entity<SelectState<SearchableVec<LocalizedOption>>>,
                  _event: &gpui_kit::component::select::SelectEvent<
                SearchableVec<LocalizedOption>,
            >,
                  cx| {
                let Some(value) = view
                    .settings
                    .theme_background_select
                    .read(cx)
                    .selected_value()
                else {
                    return;
                };
                let accent = view
                    .settings
                    .accent_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or("Cyan")
                    .to_string();
                let _ = cx.update_window(view.window_handle, |_, window, app| {
                    let mode = background_theme_mode(value, window.appearance());
                    change_color_mode(mode, window, app);
                    apply_accent_color(&accent, window, app);
                });
                view.schedule_gui_session_save(cx);
            },
        )
        .detach();
        let accent_handle = accent_select.clone();
        cx.subscribe(
            &accent_handle,
            move |view,
                  _select: gpui_kit::Entity<SelectState<SearchableVec<LocalizedOption>>>,
                  _event: &gpui_kit::component::select::SelectEvent<
                SearchableVec<LocalizedOption>,
            >,
                  cx| {
                let Some(value) = view
                    .settings
                    .accent_select
                    .read(cx)
                    .selected_value()
                    .copied()
                else {
                    return;
                };
                let _ = cx.update_window(view.window_handle, |_, window, app| {
                    apply_accent_color(value, window, app);
                });
                view.schedule_gui_session_save(cx);
            },
        )
        .detach();
        cx.observe_window_appearance(_window, |view, window, cx| {
            let selected = view
                .settings
                .theme_background_select
                .read(cx)
                .selected_value()
                .copied();
            if selected == Some("System") {
                change_color_mode(window.appearance().into(), window, cx);
                let accent = view
                    .settings
                    .accent_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or("Cyan");
                apply_accent_color(accent, window, cx);
                cx.notify();
            }
        })
        .detach();

        let mut view = Self {
            serial,
            nats,
            redis,
            backup: Default::default(),
            workspaces: Default::default(),
            response_comparison: Default::default(),
            response_captures: None,
            catalog_notes: None,
            service_event_composer: None,
            service_profiles: None,
            environment_editor: None,
            payload_examples: None,
            http_defaults: None,
            move_review: None,
            catalog_reveal: None,
            catalog_delete: None,
            external_import: None,
            response_variable: None,
            coap,
            grpc,
            runner: None,
            tx,
            snapshot: GuiSnapshot::default(),
            command_admission_blocked: false,
            has_applied_snapshot: false,
            view,
            window_handle: _window.window_handle(),
            notification: None,
            notification_generation: 0,
            traffic_redraw: None,
            tab_scroll_state: TabScrollState::default(),
            disclosures: ui_layout::Disclosures::default(),
            local_status_error: None,
            native_migration_preview_available,
            active_module: AppModule::from_persisted_index(
                persisted_session.workspace.active_module,
                persisted_session.workspace.local_services_category,
            ),
            rest,
            graphql,
            protocol: ProtocolState {
                security_preparations: Default::default(),
                sessions: protocol_sessions,
                graphql_session_id: SessionId::new("graphql-0")
                    .expect("static GraphQL session id must be valid"),
                graphql_session_sequence: 0,
                sse_session_id: SessionId::new("realtime-sse")
                    .expect("static SSE session id must be valid"),
                socketio_session_id: SessionId::new("realtime-socketio")
                    .expect("static Socket.IO session id must be valid"),
                mqtt_session_id: SessionId::new("realtime-mqtt")
                    .expect("static MQTT session id must be valid"),
            },
            realtime,
            industrial,
            local_services,
            right_panel: RightPanelState {
                collections_scroll: ScrollHandle::new(),
                tab: RightSidebarTab::from_index(persisted_session.workspace.right_sidebar_tab)
                    .unwrap_or_default(),
                collapsed_collection_ids: HashSet::new(),
                collections_panel_action: None,
                collections_panel_action_input,
                environment_panel_action: None,
                environment_panel_action_input,
                collections_search_input,
                history_search_input,
                history_browser: Default::default(),
                history_starred_only: false,
                env_search_input,
            },
            settings: SettingsState {
                language: persisted_session.settings.language,
                theme_background_select,
                accent_select,
                expand_navigation: persisted_session.settings.expand_navigation,
                sidebar_on_left: persisted_session.settings.sidebar_on_left,
            },
            software_update: software_update::SoftwareUpdate::new(
                !persisted_session.settings.skip_update_check,
                session_loaded,
            ),
            session_save_generation: 0,
            shutdown_pending: false,
            focus_handle,
        };

        view.wire_key_value_editor_inputs(
            KeyValueKind::Params,
            view.rest.active_request_id.clone(),
            cx,
        );
        view.wire_key_value_editor_inputs(
            KeyValueKind::Headers,
            view.rest.active_request_id.clone(),
            cx,
        );
        view.wire_key_value_editor_inputs(
            KeyValueKind::BodyForm,
            view.rest.active_request_id.clone(),
            cx,
        );
        view.wire_key_value_editor_inputs(
            KeyValueKind::Variables,
            view.rest.active_request_id.clone(),
            cx,
        );
        view.wire_key_value_editor_inputs(KeyValueKind::GraphqlHeaders, "graphql".to_string(), cx);
        view.wire_websocket_protocol_inputs(view.rest.active_request_id.clone(), cx);
        view.rebuild_mqtt_subscription_inputs(_window, cx);
        view.sync_graphql_tables(cx);
        view.sync_graphql_response_table(cx);
        if let Some(message) = session_load_error {
            view.set_local_toast_message(message, cx);
        }

        input_diagnostics::install(_window, cx);
        #[cfg(all(debug_assertions, target_os = "macos", not(feature = "acceptance")))]
        background_exercise::install(_window, cx);
        view
    }

    fn method_color_for(&self, method: &str, cx: &Context<Self>) -> Hsla {
        match method {
            "GET" => cx.theme().green,
            "POST" => cx.theme().blue,
            "PUT" => cx.theme().yellow,
            "DELETE" => cx.theme().red,
            _ => cx.theme().foreground,
        }
    }

    // 1. Left application rail
    fn render_left_rail(&self, cx: &Context<Self>) -> impl IntoElement {
        let active = self.active_module;
        let expanded = self.settings.expand_navigation;

        v_flex()
            .w(if expanded { px(202.) } else { RAIL_WIDTH })
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().tab_bar)
            .items_center()
            .py_3()
            .pt(TITLE_BAR_HEIGHT)
            .child(
                v_flex()
                    .id("left-rail-group")
                    .w_full()
                    .px(px(2.))
                    .items_center()
                    .when(expanded, |this| this.px_2())
                    .gap_1()
                    .child(
                        rail_button("rail-rest", IconName::Globe)
                            .selected(active == AppModule::Rest)
                            .when(expanded, |this| this.w_full().justify_start().label("REST"))
                            .accessibility_label("REST")
                            .tooltip_with_action("REST", &crate::gui::actions::OpenRest, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_module(AppModule::Rest, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-graphql", IconName::Frame)
                            .selected(active == AppModule::Graphql)
                            .when(expanded, |this| {
                                this.w_full().justify_start().label("GraphQL")
                            })
                            .accessibility_label("GraphQL")
                            .tooltip_with_action("GraphQL", &crate::gui::actions::OpenGraphql, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_module(AppModule::Graphql, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-grpc", IconName::Inspector)
                            .selected(active == AppModule::Grpc)
                            .when(expanded, |this| this.w_full().justify_start().label("gRPC"))
                            .accessibility_label("gRPC")
                            .tooltip("gRPC")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.set_module(AppModule::Grpc, cx)),
                            ),
                    )
                    .child(
                        rail_button("rail-realtime", IconName::SquareTerminal)
                            .selected(active == AppModule::Realtime)
                            .when(expanded, |this| {
                                this.w_full().justify_start().label(tr("Realtime"))
                            })
                            .accessibility_label(tr("Realtime"))
                            .tooltip_with_action(tr("Realtime"), &crate::gui::actions::OpenRealtime, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_module(AppModule::Realtime, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-network-services", IconName::LayoutDashboard)
                            .selected(active == AppModule::NetworkServices)
                            .when(expanded, |this| {
                                this.w_full().justify_start().label(tr("Network Services"))
                            })
                            .accessibility_label(tr("Network services"))
                            .tooltip_with_action(tr("Network services"), &crate::gui::actions::OpenNetworkServices, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_module(AppModule::NetworkServices, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-industrial", IconName::Building2)
                            .selected(active == AppModule::Industrial)
                            .when(expanded, |this| {
                                this.w_full().justify_start().label(tr("Industrial"))
                            })
                            .accessibility_label(tr("Industrial protocols"))
                            .tooltip_with_action(tr("Industrial protocols"), &crate::gui::actions::OpenIndustrial, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_module(AppModule::Industrial, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-industrial-services", IconName::Settings2)
                            .selected(active == AppModule::IndustrialServices)
                            .when(expanded, |this| {
                                this.w_full().justify_start().label(tr("Industrial Services"))
                            })
                            .accessibility_label(tr("Industrial services"))
                            .tooltip_with_action(tr("Industrial services"), &crate::gui::actions::OpenIndustrialServices, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_module(AppModule::IndustrialServices, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-settings", IconName::Settings)
                            .selected(active == AppModule::Settings)
                            .when(expanded, |this| {
                                this.w_full().justify_start().label(tr("Settings"))
                            })
                            .accessibility_label(tr("Settings"))
                            .tooltip_with_action(tr("Settings"), &crate::gui::actions::OpenSettings, None)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_module(AppModule::Settings, cx);
                            })),
                    ),
            )
    }

    // 2. Main workspace
    fn render_main_area(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let body = match self.active_module {
            AppModule::Grpc => v_flex()
                .size_full()
                .min_h_0()
                .child(self.render_app_header(cx))
                .child(div().flex_1().min_h_0().child(self.grpc.clone()))
                .into_any_element(),
            AppModule::Rest => self.render_rest_module(window, cx).into_any_element(),
            AppModule::Graphql => self.render_graphql_module(window, cx).into_any_element(),
            AppModule::Realtime => self.render_realtime_module(window, cx).into_any_element(),
            AppModule::NetworkServices => self
                .render_network_services_module(cx)
                .into_any_element(),
            AppModule::Industrial => self.render_industrial_module(window, cx).into_any_element(),
            AppModule::IndustrialServices => self
                .render_industrial_services_module(window, cx)
                .into_any_element(),
            AppModule::Settings => self.render_settings_module(cx).into_any_element(),
        };

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(body)
            .into_any_element()
    }

    fn workspace_utilities_visible(&self) -> bool {
        if self.active_module == AppModule::Rest && self.runner.as_ref().is_some_and(|r| r.active) {
            return false;
        }
        matches!(self.active_module, AppModule::Rest | AppModule::Grpc)
            || (self.active_module == AppModule::Realtime
                && matches!(self.realtime.mode, RealtimeMode::Tcp | RealtimeMode::Udp))
    }

    // 3. Right utility rail
    fn render_right_rail(&self, cx: &Context<Self>) -> impl IntoElement {
        if !self.workspace_utilities_visible() {
            return div().into_any_element();
        }

        let active = self.right_panel.tab;

        v_flex()
            .w(RAIL_WIDTH)
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().tab_bar)
            .items_center()
            .py_3()
            .pt(TITLE_BAR_HEIGHT)
            .child(
                v_flex()
                    .id("right-rail-group")
                    .gap_1()
                    .child(
                        rail_button("rail-collections", IconName::FolderClosed)
                            .selected(active == RightSidebarTab::Collections)
                            .accessibility_label(tr("Collections"))
                            .tooltip(tr("Collections"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_right_sidebar_tab(RightSidebarTab::Collections, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-history", IconName::Undo2)
                            .selected(active == RightSidebarTab::History)
                            .accessibility_label(tr("History"))
                            .tooltip(tr("History"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_right_sidebar_tab(RightSidebarTab::History, cx);
                            })),
                    )
                    .child(
                        rail_button("rail-env", IconName::Globe)
                            .selected(active == RightSidebarTab::Env)
                            .accessibility_label(tr("Environments"))
                            .tooltip(tr("Environments"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_right_sidebar_tab(RightSidebarTab::Env, cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl Render for RustmanAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let context = self.network_context(self.nats.read(cx).request_id().map(String::as_str));
        self.nats.update(cx, |view, _| view.set_context(context, self.snapshot.tls_profiles.clone()));
        let context = self.network_context(self.redis.read(cx).request_id().map(String::as_str));
        self.redis.update(cx, |view, cx| view.set_context(context, &self.snapshot.tls_profiles, cx));
        self.sync_simulation_visibility();
        self.sync_simulation_rule_policy(window, cx);
        use gpui_kit::component::StyledExt as _;
        if self.workspaces.frozen {
            let updating = self.software_update.restarting();
            return v_flex().size_full().p_6().gap_4().justify_center().items_center()
                .bg(cx.theme().background)
                .child(gpui_kit::component::label::Label::new(tr(if updating { "Updating Rustman" } else { "Switching workspace" })).font_semibold())
                .child(gpui_kit::component::label::Label::new(self.workspaces.failure.clone().unwrap_or_else(|| tr("Saving drafts and closing owned connections, services and databases before restart...").into())).max_w(px(640.)).whitespace_normal())
                .when(self.workspaces.failure.is_some(), |this| this.child(Button::new("workspace-shutdown-failed-quit").label(tr("Quit Rustman")).on_click(|_, _, cx| cx.quit())))
                .into_any_element();
        }
        self.on_update_startup(window, cx);
        let sidebar_on_left = self.settings.sidebar_on_left && self.workspace_utilities_visible();
        let last_error = self
            .snapshot
            .status
            .last_error
            .as_deref()
            .or(self.local_status_error.as_deref())
            .or(self
                .workspaces
                .recovery
                .then_some("No workspace is active; choose a directory to recover"));
        let status_details = last_error.map(str::to_owned);
        let status_bar_content = match status_bar_display(self.snapshot.status.is_busy, last_error)
        {
            StatusBarDisplay::Busy => h_flex()
                .gap_1()
                .text_color(cx.theme().info)
                .child(Icon::new(IconName::Loader).size(px(13.)))
                .child(tr("Busy"))
                .into_any_element(),
            StatusBarDisplay::Error(message) => h_flex()
                .min_w_0()
                .gap_1()
                .text_color(cx.theme().danger)
                .child(Icon::new(IconName::CircleX).size(px(13.)))
                .child(div().min_w_0().max_w(px(720.)).truncate().child(message))
                .into_any_element(),
            StatusBarDisplay::Ready => h_flex()
                .gap_1()
                .child(Icon::new(IconName::CircleCheck).size(px(13.)))
                .child(tr("Ready"))
                .into_any_element(),
        };
        let content = v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                // Core four-column layout
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(self.workspaces.recovery, |this| {
                        this.child(self.render_workspace_recovery(cx))
                    })
                    .when(!self.workspaces.recovery, |this| {
                        this.child(self.render_left_rail(cx)) // 1. Left Rail
                            .when(sidebar_on_left, |this| {
                                this.child(self.render_right_rail(cx))
                                    .child(self.render_right_panel(cx))
                            })
                            .child(self.render_main_area(window, cx)) // 2. Main Workspace (Flex)
                            .when(!sidebar_on_left, |this| {
                                this.child(self.render_right_rail(cx))
                                    .child(self.render_right_panel(cx))
                            })
                    }),
            )
            .child(
                // Bottom status bar
                h_flex()
                    .h_6()
                    .min_w_0()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().tab_bar)
                    .px_3()
                    .gap_3()
                    .items_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().min_w_0().overflow_hidden().child(status_bar_content))
                    .when_some(status_details, |bar, message| bar.child(
                        Button::new("status-error-details").xsmall().ghost()
                            .label(tr("Details")).icon(IconName::Info)
                            .accessibility_label(tr("Inspect operation error details"))
                            .tooltip(tr("Inspect the current error without retrying the operation"))
                            .on_click(cx.listener(move |this, _, _, cx| this.open_status_details(message.clone(), cx))),
                    )),
            )
            .into_any_element();

        if crate::updater::awaiting_confirmation() {
            // Paint the real workspace for the launch check, but do not admit edits
            // on an installation that may still be rolled back.
            return div()
                .relative().size_full()
                .capture_key_down(|_, _, cx| cx.stop_propagation())
                .child(content)
                .child(v_flex().absolute().inset_0().occlude().items_center().justify_center()
                    .bg(cx.theme().background).child(tr("Checking workspace...")))
                .into_any_element();
        }
        div()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::handle_shortcuts_help))
            .on_action(cx.listener(|this, _: &crate::gui::actions::QuickOpen, window, cx| this.open_quick_open(window, cx)))
            .on_action(cx.listener(Self::handle_save_shortcut))
            .on_action(cx.listener(Self::handle_reload_shortcut))
            .on_action(cx.listener(Self::handle_send_shortcut))
            .on_action(cx.listener(Self::handle_new_tab_shortcut))
            .on_action(cx.listener(Self::handle_close_tab_shortcut))
            .on_action(cx.listener(Self::handle_next_tab_shortcut))
            .on_action(cx.listener(Self::handle_previous_tab_shortcut))
            .on_action(cx.listener(Self::handle_focus_endpoint_shortcut))
            .on_action(cx.listener(Self::handle_open_rest))
            .on_action(cx.listener(Self::handle_open_graphql))
            .on_action(cx.listener(Self::handle_open_realtime))
            .on_action(cx.listener(Self::handle_open_network_services))
            .on_action(cx.listener(Self::handle_open_industrial))
            .on_action(cx.listener(Self::handle_open_industrial_services))
            .on_action(cx.listener(Self::handle_open_settings))
            .child(content)
            .when_some(self.notification.clone(), |this, notification| {
                this.child(
                    ui_layout::notification_anchor()
                        .child(div().w(px(420.)).max_w_full().child(notification)),
                )
            })
            .into_any_element()
    }
}

impl Focusable for RustmanAppView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Drop for RustmanAppView {
    fn drop(&mut self) {
        self.software_update.cancel_download();
        let _ = self.protocol.sessions.send(ProtocolCommand::Shutdown);
        let _ = self.industrial.runtime.send(IndustrialCommand::Shutdown);
        self.industrial.dlt645_runtime.stop();
        self.industrial.snmp_runtime.stop();
        self.industrial.snmp_service_runtime.stop();
        self.industrial.snmp_receiver_runtime.stop();
        self.industrial.snmp_sender_runtime.stop();
    }
}
