//! Versioned GUI-only state stored alongside the selected native workspace.
use rustman_application::{
    desktop::DesktopRepository,
    documents::{DocumentKey, StorageError},
    domain::WorkspaceId,
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use crate::gui::{
    protocol::MqttQos,
    realtime::{MqttSubscriptionDraft, RealtimeDrafts},
    session::{
        GraphqlDraft, GuiSessionData, GuiSettingsDraft, LocalServicesDraft,
        PersistedGraphqlWorkspace, PersistedRealtimeState, WebSocketProtocolDraft, WorkspaceDraft,
    },
    snapshot::KeyValueItem,
};

const VERSION: u32 = 1;
const LEGACY_GUI_SESSION_VERSION_V9: u32 = 9;
const LEGACY_GUI_SESSION_VERSION_V11: u32 = 11;
const MAX_SESSION_BYTES: usize = 1024 * 1024;

mod backup;
pub(crate) use backup::GuiHostStateValidator;

#[derive(Clone)]
pub(crate) struct NativeGuiSessionRepository {
    records: RecordStoreHandle,
    workspace_id: WorkspaceId,
}

#[derive(Debug)]
pub(crate) struct LoadedNativeGuiSession {
    pub(crate) revision: Option<RecordRevision>,
    pub(crate) session: GuiSessionData,
    pub(crate) legacy_protocols: Option<LegacyProtocolDrafts>,
}

#[derive(Clone, Debug)]
pub(crate) struct LegacyProtocolDrafts {
    pub(crate) graphql_tabs: Vec<GraphqlDraft>,
    pub(crate) graphql_active_index: usize,
    pub(crate) realtime: RealtimeDrafts,
}

struct DecodedGuiSession {
    session: GuiSessionData,
    legacy_protocols: Option<LegacyProtocolDrafts>,
}

/// Uses the same serialized document and validation as the storage commit.
pub(crate) fn preflight_session(workspace_id: WorkspaceId, session: &GuiSessionData) -> Result<(), StorageError> {
    encode_session(workspace_id, session).map(|_| ())
}

pub(crate) fn with_industrial_points(
    mut session: GuiSessionData, protocol: &str, profile_id: &str,
    points: Vec<crate::gui::session::IndustrialSimulatorPointDraft>,
) -> Result<GuiSessionData, StorageError> {
    let profile = session.local_services.industrial_profiles.get_mut(protocol)
        .and_then(|profiles| profiles.iter_mut().find(|p| p.id == profile_id))
        .ok_or_else(|| StorageError::InvalidInput("Industrial profile changed; reopen the edit".into()))?;
    profile.points.clone_from(&points);
    session.local_services.industrial_points.insert(protocol.to_string(), points);
    Ok(session)
}

fn encode_session(workspace_id: WorkspaceId, session: &GuiSessionData) -> Result<String, StorageError> {
        if session.version != GuiSessionData::default().version {
            return Err(StorageError::InvalidInput(
                "Unsupported native GUI session version".into(),
            ));
        }
        rustman_iot_application::validate_point_lists(&session.workspace.industrial_point_lists).map_err(StorageError::InvalidInput)?;
        session.workspace.bacnet_workspace.validate().map_err(StorageError::InvalidInput)?;
        session.workspace.iec104_workspace.connection_options().map_err(StorageError::InvalidInput)?;
        session.workspace.dlt645_workspace.connection().map_err(StorageError::InvalidInput)?;
        session.workspace.dlt645_workspace.read().map_err(StorageError::InvalidInput)?;
        session.workspace.snmp_workspace.validate().map_err(StorageError::InvalidInput)?;
        if let Some(agent) = &session.workspace.snmp_agent { agent.validate().map_err(StorageError::InvalidInput)?; }
        if let Some(receiver) = &session.workspace.snmp_receiver { receiver.validate().map_err(StorageError::InvalidInput)?; }
        if let Some(sender) = &session.workspace.snmp_sender { sender.validate().map_err(StorageError::InvalidInput)?; }
        crate::gui::session::monitoring::validate_monitor_drafts(
            &session.workspace.opcua_monitor_groups,
        )
        .map_err(StorageError::InvalidInput)?;
        let value = serde_json::to_string(&NativeGuiSessionDocument {
            version: VERSION,
            workspace_id,
            session: session.clone(),
        })
        .map_err(|_| StorageError::InvalidDocument)?;
        if value.len() > MAX_SESSION_BYTES {
            return Err(StorageError::InvalidInput(
                "Native GUI session exceeds 1 MiB".into(),
            ));
        }
    Ok(value)
}

impl NativeGuiSessionRepository {
    pub(crate) fn new(records: RecordStoreHandle, workspace_id: WorkspaceId) -> Self {
        Self {
            records,
            workspace_id,
        }
    }

    pub(crate) async fn load(&self) -> Result<LoadedNativeGuiSession, StorageError> {
        if let Some(session) = self.load_native().await? {
            return Ok(session);
        }
        let Some(desktop) = DesktopRepository::new(self.workspace_id, self.records.clone())
            .load()
            .await?
        else {
            return Ok(self.default_session());
        };
        let Some(opaque) = desktop.value.opaque_host_state else {
            return Ok(self.default_session());
        };
        if opaque.len() > MAX_SESSION_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let decoded = decode_gui_session(&opaque)?;
        if decoded.legacy_protocols.is_some() {
            return Ok(LoadedNativeGuiSession {
                revision: None,
                session: decoded.session,
                legacy_protocols: decoded.legacy_protocols,
            });
        }
        match self.save(&decoded.session, None).await {
            Ok(revision) => Ok(LoadedNativeGuiSession {
                revision: Some(revision),
                session: decoded.session,
                legacy_protocols: None,
            }),
            Err(StorageError::Conflict) => self.load_native().await?.ok_or(StorageError::Conflict),
            Err(error) => Err(error),
        }
    }

    async fn load_native(&self) -> Result<Option<LoadedNativeGuiSession>, StorageError> {
        let mut records = self.records.read(&[self.key()]).await?;
        if records.len() != 1 {
            return Err(StorageError::Protocol(
                "Invalid native GUI session response".into(),
            ));
        }
        let Some(record) = records.pop().flatten() else {
            return Ok(None);
        };
        let value = record.value.ok_or(StorageError::InvalidDocument)?;
        if value.len() > MAX_SESSION_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let document: NativeGuiSessionDocument = match decode_exact(&value) {
            Ok(document) => document,
            Err(_) => {
                let decoded = migrate_legacy_gui_session(&value, self.workspace_id)?;
                if decoded.legacy_protocols.is_some() {
                    return Ok(Some(LoadedNativeGuiSession {
                        revision: Some(record.revision),
                        session: decoded.session,
                        legacy_protocols: decoded.legacy_protocols,
                    }));
                }
                let revision = self.save(&decoded.session, Some(record.revision)).await?;
                return Ok(Some(LoadedNativeGuiSession {
                    revision: Some(revision),
                    session: decoded.session,
                    legacy_protocols: None,
                }));
            }
        };
        if document.version != VERSION
            || document.workspace_id != self.workspace_id
            || document.session.version != GuiSessionData::default().version
        {
            return Err(StorageError::InvalidDocument);
        }
        rustman_iot_application::validate_point_lists(&document.session.workspace.industrial_point_lists).map_err(StorageError::InvalidInput)?;
        document.session.workspace.bacnet_workspace.validate().map_err(StorageError::InvalidInput)?;
        document.session.workspace.iec104_workspace.connection_options().map_err(StorageError::InvalidInput)?;
        document.session.workspace.dlt645_workspace.connection().map_err(StorageError::InvalidInput)?;
        document.session.workspace.dlt645_workspace.read().map_err(StorageError::InvalidInput)?;
        document.session.workspace.snmp_workspace.validate().map_err(StorageError::InvalidInput)?;
        if let Some(agent) = &document.session.workspace.snmp_agent { agent.validate().map_err(StorageError::InvalidInput)?; }
        if let Some(receiver) = &document.session.workspace.snmp_receiver { receiver.validate().map_err(StorageError::InvalidInput)?; }
        if let Some(sender) = &document.session.workspace.snmp_sender { sender.validate().map_err(StorageError::InvalidInput)?; }
        crate::gui::session::monitoring::validate_monitor_drafts(
            &document.session.workspace.opcua_monitor_groups,
        )
        .map_err(StorageError::InvalidInput)?;
        Ok(Some(LoadedNativeGuiSession {
            revision: Some(record.revision),
            session: document.session,
            legacy_protocols: None,
        }))
    }

    pub(crate) async fn save(
        &self,
        session: &GuiSessionData,
        expected: Option<RecordRevision>,
    ) -> Result<RecordRevision, StorageError> {
        let value = encode_session(self.workspace_id, session)?;
        let revisions = self
            .records
            .commit(&[RecordMutation {
                key: self.key(),
                expected_revision: expected,
                value: Some(value),
            }])
            .await?;
        let [revision] = revisions.as_slice() else {
            return Err(StorageError::Protocol(
                "Invalid native GUI session acknowledgment".into(),
            ));
        };
        Ok(*revision)
    }

    fn key(&self) -> DocumentKey {
        DocumentKey::new("native-gui-session", self.workspace_id.to_string())
            .expect("bounded workspace identity")
    }

    fn default_session(&self) -> LoadedNativeGuiSession {
        LoadedNativeGuiSession {
            revision: None,
            session: GuiSessionData::default(),
            legacy_protocols: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeGuiSessionDocument {
    version: u32,
    workspace_id: WorkspaceId,
    session: GuiSessionData,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyNativeGuiSessionDocumentV9 {
    version: u32,
    workspace_id: WorkspaceId,
    session: LegacyGuiSessionDataV9,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyGuiSessionDataV9 {
    version: u32,
    workspace: LegacyWorkspaceDraftV9,
    rest_variables: HashMap<String, Vec<KeyValueItem>>,
    websocket_protocols: HashMap<String, Vec<WebSocketProtocolDraft>>,
    graphql: LegacyGraphqlWorkspaceV9,
    realtime: LegacyRealtimeDraftsV9,
    settings: GuiSettingsDraft,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyWorkspaceDraftV9 {
    active_module: usize,
    right_sidebar_tab: usize,
    request_pane_tab: usize,
    response_pane_tab: usize,
    graphql_tab: usize,
    graphql_response_tab: usize,
    realtime_mode: usize,
    realtime_tab: usize,
    industrial_mode: usize,
}

impl From<LegacyWorkspaceDraftV9> for WorkspaceDraft {
    fn from(workspace: LegacyWorkspaceDraftV9) -> Self {
        Self {
            industrial_connections: Default::default(),
            grpc_request_id: None,
            shared_request_id: None,
            serial_request_id: None,
            coap_request_id: None,
            nats_request_id: None,
            redis_request_id: None,
            opcua_security: Default::default(),
            opcua_monitor_groups: Default::default(),
            industrial_point_lists: Default::default(),
            bacnet_workspace: Default::default(),
            iec104_workspace: Default::default(),
            dlt645_workspace: Default::default(),
            snmp_workspace: Default::default(),
            snmp_agent: None,
            snmp_receiver: None,
            snmp_sender: None,
            modbus_serial: Default::default(),
            active_module: workspace.active_module,
            right_sidebar_tab: workspace.right_sidebar_tab,
            request_pane_tab: workspace.request_pane_tab,
            response_pane_tab: workspace.response_pane_tab,
            graphql_tab: workspace.graphql_tab,
            graphql_response_tab: workspace.graphql_response_tab,
            realtime_mode: workspace.realtime_mode,
            realtime_tab: workspace.realtime_tab,
            industrial_mode: workspace.industrial_mode,
            local_services_category: 0,
        }
    }
}

impl Default for LegacyWorkspaceDraftV9 {
    fn default() -> Self {
        let workspace = WorkspaceDraft::default();
        Self {
            active_module: workspace.active_module,
            right_sidebar_tab: workspace.right_sidebar_tab,
            request_pane_tab: workspace.request_pane_tab,
            response_pane_tab: workspace.response_pane_tab,
            graphql_tab: workspace.graphql_tab,
            graphql_response_tab: workspace.graphql_response_tab,
            realtime_mode: workspace.realtime_mode,
            realtime_tab: workspace.realtime_tab,
            industrial_mode: workspace.industrial_mode,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyGraphqlWorkspaceV9 {
    tabs: Vec<LegacyGraphqlDraftV9>,
    active_index: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyGraphqlDraftV9 {
    title: String,
    url: String,
    query: String,
    variables: String,
    operation_name: String,
    headers: Vec<crate::gui::session::GraphqlHeaderDraft>,
    auth_enabled: bool,
    auth_type: String,
    auth_username: String,
}

impl Default for LegacyGraphqlDraftV9 {
    fn default() -> Self {
        let draft = GraphqlDraft::default();
        Self {
            title: draft.title,
            url: draft.url,
            query: draft.query,
            variables: draft.variables,
            operation_name: draft.operation_name,
            headers: draft.headers,
            auth_enabled: draft.auth_enabled,
            auth_type: draft.auth_type,
            auth_username: draft.auth_username,
        }
    }
}

impl From<LegacyGraphqlDraftV9> for GraphqlDraft {
    fn from(draft: LegacyGraphqlDraftV9) -> Self {
        Self {
            request_id: None,
            title: draft.title,
            url: draft.url,
            query: draft.query,
            variables: draft.variables,
            operation_name: draft.operation_name,
            headers: draft.headers,
            auth_enabled: draft.auth_enabled,
            auth_type: draft.auth_type,
            auth_username: draft.auth_username,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyRealtimeDraftsV9 {
    sse_url: String,
    sse_event: String,
    socketio_url: String,
    socketio_path: String,
    socketio_event: String,
    socketio_message: String,
    socketio_auth_type: String,
    socketio_auth_enabled: bool,
    mqtt_url: String,
    mqtt_event: String,
    mqtt_message: String,
    mqtt_client_id: String,
    mqtt_username: String,
    mqtt_keep_alive: String,
    #[serde(deserialize_with = "deserialize_legacy_mqtt_clean_session")]
    mqtt_clean_session: bool,
    mqtt_last_will_topic: String,
    mqtt_last_will_message: String,
    mqtt_last_will_qos: MqttQos,
    mqtt_last_will_retain: bool,
    mqtt_publish_qos: MqttQos,
    mqtt_publish_retain: bool,
    mqtt_subscriptions: Vec<MqttSubscriptionDraft>,
    mqtt_log_tabs: Vec<String>,
    mqtt_active_sub: usize,
    mqtt_active_log: usize,
}

impl LegacyRealtimeDraftsV9 {
    fn into_runtime(self) -> RealtimeDrafts {
        RealtimeDrafts {
            sse_request_id: None,
            sse_url: self.sse_url,
            sse_event: self.sse_event,
            socketio_request_id: None,
            socketio_url: self.socketio_url,
            socketio_path: self.socketio_path,
            socketio_event: self.socketio_event,
            socketio_message: self.socketio_message,
            socketio_encoding: Default::default(),
            socketio_request_ack: false,
            socketio_attachments: Vec::new(),
            socketio_auth_type: self.socketio_auth_type,
            socketio_auth_enabled: self.socketio_auth_enabled,
            socketio_auth_token: String::new(),
            mqtt_request_id: None,
            mqtt_url: self.mqtt_url,
            mqtt_event: self.mqtt_event,
            mqtt_message: self.mqtt_message,
            mqtt_encoding: Default::default(),
            mqtt_client_id: self.mqtt_client_id,
            mqtt_username: self.mqtt_username,
            mqtt_password: String::new(),
            mqtt_keep_alive: self.mqtt_keep_alive,
            mqtt_clean_session: self.mqtt_clean_session,
            mqtt_last_will_topic: self.mqtt_last_will_topic,
            mqtt_last_will_message: self.mqtt_last_will_message,
            mqtt_last_will_qos: self.mqtt_last_will_qos,
            mqtt_last_will_retain: self.mqtt_last_will_retain,
            mqtt_publish_qos: self.mqtt_publish_qos,
            mqtt_publish_retain: self.mqtt_publish_retain,
            mqtt_subscriptions: self.mqtt_subscriptions,
            mqtt_log_tabs: self.mqtt_log_tabs,
            mqtt_active_sub: self.mqtt_active_sub,
            mqtt_active_log: self.mqtt_active_log,
        }
    }
}

impl Default for LegacyRealtimeDraftsV9 {
    fn default() -> Self {
        let drafts = RealtimeDrafts::default();
        Self {
            sse_url: drafts.sse_url,
            sse_event: drafts.sse_event,
            socketio_url: drafts.socketio_url,
            socketio_path: drafts.socketio_path,
            socketio_event: drafts.socketio_event,
            socketio_message: drafts.socketio_message,
            socketio_auth_type: drafts.socketio_auth_type,
            socketio_auth_enabled: drafts.socketio_auth_enabled,
            mqtt_url: drafts.mqtt_url,
            mqtt_event: drafts.mqtt_event,
            mqtt_message: drafts.mqtt_message,
            mqtt_client_id: drafts.mqtt_client_id,
            mqtt_username: drafts.mqtt_username,
            mqtt_keep_alive: drafts.mqtt_keep_alive,
            mqtt_clean_session: drafts.mqtt_clean_session,
            mqtt_last_will_topic: drafts.mqtt_last_will_topic,
            mqtt_last_will_message: drafts.mqtt_last_will_message,
            mqtt_last_will_qos: drafts.mqtt_last_will_qos,
            mqtt_last_will_retain: drafts.mqtt_last_will_retain,
            mqtt_publish_qos: drafts.mqtt_publish_qos,
            mqtt_publish_retain: drafts.mqtt_publish_retain,
            mqtt_subscriptions: drafts.mqtt_subscriptions,
            mqtt_log_tabs: drafts.mqtt_log_tabs,
            mqtt_active_sub: drafts.mqtt_active_sub,
            mqtt_active_log: drafts.mqtt_active_log,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyNativeGuiSessionDocument {
    version: u32,
    workspace_id: WorkspaceId,
    session: LegacyGuiSessionData,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyGuiSessionData {
    version: u32,
    workspace: WorkspaceDraft,
    rest_variables: HashMap<String, Vec<KeyValueItem>>,
    websocket_protocols: HashMap<String, Vec<WebSocketProtocolDraft>>,
    graphql: LegacyGraphqlWorkspace,
    realtime: LegacyRealtimeDrafts,
    local_services: LocalServicesDraft,
    settings: GuiSettingsDraft,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyGraphqlWorkspace {
    tabs: Vec<GraphqlDraft>,
    active_index: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyRealtimeDrafts {
    sse_request_id: Option<String>,
    sse_url: String,
    sse_event: String,
    socketio_request_id: Option<String>,
    socketio_url: String,
    socketio_path: String,
    socketio_event: String,
    socketio_message: String,
    socketio_auth_type: String,
    socketio_auth_enabled: bool,
    mqtt_request_id: Option<String>,
    mqtt_url: String,
    mqtt_event: String,
    mqtt_message: String,
    mqtt_client_id: String,
    mqtt_username: String,
    mqtt_keep_alive: String,
    #[serde(deserialize_with = "deserialize_legacy_mqtt_clean_session")]
    mqtt_clean_session: bool,
    mqtt_last_will_topic: String,
    mqtt_last_will_message: String,
    mqtt_last_will_qos: MqttQos,
    mqtt_last_will_retain: bool,
    mqtt_publish_qos: MqttQos,
    mqtt_publish_retain: bool,
    mqtt_subscriptions: Vec<MqttSubscriptionDraft>,
    mqtt_log_tabs: Vec<String>,
    mqtt_active_sub: usize,
    mqtt_active_log: usize,
}

fn deserialize_legacy_mqtt_clean_session<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum CleanSessionRepresentation {
        Boolean(bool),
        Text(String),
    }

    match CleanSessionRepresentation::deserialize(deserializer)? {
        CleanSessionRepresentation::Boolean(value) => Ok(value),
        CleanSessionRepresentation::Text(value) => {
            match value.trim().to_ascii_lowercase().as_str() {
                "" | "on" | "true" | "yes" | "1" => Ok(true),
                "off" | "false" | "no" | "0" => Ok(false),
                _ => Err(serde::de::Error::custom(
                    "MQTT clean session must be a boolean or On/Off",
                )),
            }
        }
    }
}

fn decode_gui_session(value: &str) -> Result<DecodedGuiSession, StorageError> {
    if let Ok(session) = decode_exact::<GuiSessionData>(value) {
        if session.version == GuiSessionData::default().version {
            return Ok(DecodedGuiSession {
                session,
                legacy_protocols: None,
            });
        }
    }
    if let Ok(legacy) = decode_exact::<LegacyGuiSessionData>(value) {
        return migrate_legacy_gui_session_data(legacy);
    }
    let legacy: LegacyGuiSessionDataV9 =
        decode_exact(value).map_err(|_| StorageError::InvalidDocument)?;
    migrate_legacy_gui_session_data_v9(legacy)
}

fn migrate_legacy_gui_session(
    value: &str,
    expected_workspace_id: WorkspaceId,
) -> Result<DecodedGuiSession, StorageError> {
    if let Ok(document) = decode_exact::<LegacyNativeGuiSessionDocument>(value) {
        if document.version != VERSION || document.workspace_id != expected_workspace_id {
            return Err(StorageError::InvalidDocument);
        }
        return migrate_legacy_gui_session_data(document.session);
    }
    let document: LegacyNativeGuiSessionDocumentV9 =
        decode_exact(value).map_err(|_| StorageError::InvalidDocument)?;
    if document.version != VERSION || document.workspace_id != expected_workspace_id {
        return Err(StorageError::InvalidDocument);
    }
    migrate_legacy_gui_session_data_v9(document.session)
}

fn migrate_legacy_gui_session_data_v9(
    session: LegacyGuiSessionDataV9,
) -> Result<DecodedGuiSession, StorageError> {
    if session.version != LEGACY_GUI_SESSION_VERSION_V9 || session.graphql.tabs.len() > 1_024 {
        return Err(StorageError::InvalidDocument);
    }
    let LegacyGuiSessionDataV9 {
        workspace,
        rest_variables,
        websocket_protocols,
        graphql,
        realtime,
        settings,
        ..
    } = session;
    let mut graphql_tabs = graphql
        .tabs
        .into_iter()
        .map(GraphqlDraft::from)
        .collect::<Vec<_>>();
    if graphql_tabs.is_empty() {
        graphql_tabs.push(GraphqlDraft::default());
    }
    let graphql_active_index = graphql
        .active_index
        .min(graphql_tabs.len().saturating_sub(1));
    let mut realtime = realtime.into_runtime();
    realtime.normalize_mqtt_log_tabs();
    let persisted_realtime = PersistedRealtimeState::from_runtime(&realtime);

    Ok(DecodedGuiSession {
        session: GuiSessionData {
            tcp: Default::default(),
            udp: Default::default(),
            version: GuiSessionData::default().version,
            workspace: workspace.into(),
            rest_variables,
            websocket_protocols,
            graphql: PersistedGraphqlWorkspace::default(),
            realtime: persisted_realtime,
            local_services: LocalServicesDraft::default(),
            settings,
        },
        legacy_protocols: Some(LegacyProtocolDrafts {
            graphql_tabs,
            graphql_active_index,
            realtime,
        }),
    })
}

fn migrate_legacy_gui_session_data(
    session: LegacyGuiSessionData,
) -> Result<DecodedGuiSession, StorageError> {
    if session.version != LEGACY_GUI_SESSION_VERSION_V11
        || !legacy_protocol_content_is_native(&session)
    {
        return Err(StorageError::InvalidDocument);
    }
    let LegacyGuiSessionData {
        workspace,
        rest_variables,
        websocket_protocols,
        graphql,
        realtime,
        local_services,
        settings,
        ..
    } = session;
    let mut seen = HashSet::new();
    let request_ids = graphql
        .tabs
        .iter()
        .filter_map(|draft| draft.request_id.clone())
        .filter(|request_id| seen.insert(request_id.clone()))
        .collect::<Vec<_>>();
    let active_request_id = graphql
        .tabs
        .get(graphql.active_index)
        .and_then(|draft| draft.request_id.clone())
        .filter(|request_id| request_ids.contains(request_id))
        .or_else(|| request_ids.first().cloned());

    Ok(DecodedGuiSession {
        session: GuiSessionData {
            tcp: Default::default(),
            udp: Default::default(),
            version: GuiSessionData::default().version,
            workspace,
            rest_variables,
            websocket_protocols,
            graphql: PersistedGraphqlWorkspace {
                request_ids,
                active_request_id,
            },
            realtime: PersistedRealtimeState {
                tcp_request_id: None,
                udp_request_id: None,
                sse_request_id: realtime.sse_request_id,
                socketio_request_id: realtime.socketio_request_id,
                mqtt_request_id: realtime.mqtt_request_id,
                mqtt_log_tabs: realtime.mqtt_log_tabs,
                mqtt_active_sub: realtime.mqtt_active_sub,
                mqtt_active_log: realtime.mqtt_active_log,
            },
            local_services,
            settings,
        },
        legacy_protocols: None,
    })
}

fn legacy_protocol_content_is_native(session: &LegacyGuiSessionData) -> bool {
    let graphql_is_native = session.graphql.tabs.iter().all(|draft| {
        draft
            .request_id
            .as_deref()
            .is_some_and(|request_id| !request_id.trim().is_empty())
            || *draft == GraphqlDraft::default()
    });
    let defaults = RealtimeDrafts::default();
    let realtime = &session.realtime;
    let sse_is_native = has_native_request_id(&realtime.sse_request_id)
        || (realtime.sse_url == defaults.sse_url && realtime.sse_event == defaults.sse_event);
    let socketio_is_native = has_native_request_id(&realtime.socketio_request_id)
        || (realtime.socketio_url == defaults.socketio_url
            && realtime.socketio_path == defaults.socketio_path
            && realtime.socketio_event == defaults.socketio_event
            && realtime.socketio_message == defaults.socketio_message
            && realtime.socketio_auth_type == defaults.socketio_auth_type
            && realtime.socketio_auth_enabled == defaults.socketio_auth_enabled);
    let mqtt_is_native = has_native_request_id(&realtime.mqtt_request_id)
        || (realtime.mqtt_url == defaults.mqtt_url
            && realtime.mqtt_event == defaults.mqtt_event
            && realtime.mqtt_message == defaults.mqtt_message
            && realtime.mqtt_client_id == defaults.mqtt_client_id
            && realtime.mqtt_username == defaults.mqtt_username
            && realtime.mqtt_keep_alive == defaults.mqtt_keep_alive
            && realtime.mqtt_clean_session == defaults.mqtt_clean_session
            && realtime.mqtt_last_will_topic == defaults.mqtt_last_will_topic
            && realtime.mqtt_last_will_message == defaults.mqtt_last_will_message
            && realtime.mqtt_last_will_qos == defaults.mqtt_last_will_qos
            && realtime.mqtt_last_will_retain == defaults.mqtt_last_will_retain
            && realtime.mqtt_publish_qos == defaults.mqtt_publish_qos
            && realtime.mqtt_publish_retain == defaults.mqtt_publish_retain
            && realtime.mqtt_subscriptions == defaults.mqtt_subscriptions);
    graphql_is_native && sse_is_native && socketio_is_native && mqtt_is_native
}

fn has_native_request_id(request_id: &Option<String>) -> bool {
    request_id
        .as_deref()
        .is_some_and(|request_id| !request_id.trim().is_empty())
}

fn decode_exact<T>(input: &str) -> Result<T, serde_json::Error>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    let value: T = serde_json::from_str(input)?;
    let canonical = serde_json::to_value(&value)?;
    let original: serde_json::Value = serde_json::from_str(input)?;
    if canonical == original {
        Ok(value)
    } else {
        Err(serde_json::Error::io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "document does not round-trip exactly",
        )))
    }
}
