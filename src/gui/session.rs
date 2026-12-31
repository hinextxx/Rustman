//! Versioned GUI-only state shared by native persistence and presentation code.

pub(crate) mod modbus;
pub(crate) mod industrial_connections;
pub(crate) mod monitoring;

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::gui::realtime::RealtimeDrafts;
use crate::gui::snapshot::KeyValueItem;
use rustman_application::simulator::{
    HttpHeaderConfig, HttpResponseConfig, HttpRouteConfig, HttpRouteMethod, SimulatorKind,
};

const GUI_SESSION_VERSION: u32 = 12;

pub use rustman_iot_application::definitions::PointDefinition as IndustrialSimulatorPointDraft;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IndustrialSimulatorProfileDraft {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub settings: BTreeMap<String, String>,
    pub points: Vec<IndustrialSimulatorPointDraft>,
}

impl Default for IndustrialSimulatorProfileDraft {
    fn default() -> Self {
        default_industrial_simulator_profile("modbus")
    }
}

impl IndustrialSimulatorProfileDraft {
    pub fn setting(&self, key: &str, fallback: &str) -> String {
        self.settings
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalServiceProfileDraft {
    pub name: String,
    pub bind: String,
    pub scenario: String,
    pub seed: String,
    pub allow_non_loopback: bool,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub config_fields: HashMap<String, String>,
}

impl Default for LocalServiceProfileDraft {
    fn default() -> Self {
        Self {
            name: "Local service".to_string(),
            bind: "127.0.0.1:0".to_string(),
            scenario: "basic".to_string(),
            seed: "0".to_string(),
            allow_non_loopback: false,
            config_fields: HashMap::new(),
        }
    }
}

impl LocalServiceProfileDraft {
    pub fn for_kind(kind: SimulatorKind) -> Self {
        Self {
            name: format!("Local {} service", kind.label()),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalServicesDraft {
    pub active_network_kind: usize,
    pub active_industrial_kind: usize,
    pub profiles: HashMap<SimulatorKind, LocalServiceProfileDraft>,
    pub http_routes: Vec<HttpRouteConfig>,
    pub industrial_points: HashMap<String, Vec<IndustrialSimulatorPointDraft>>,
    pub industrial_profiles: HashMap<String, Vec<IndustrialSimulatorProfileDraft>>,
    pub active_industrial_profiles: HashMap<String, String>,
}

impl Default for LocalServicesDraft {
    fn default() -> Self {
        let profiles = [
            SimulatorKind::Http,
            SimulatorKind::WebSocket,
            SimulatorKind::Graphql,
            SimulatorKind::Sse,
            SimulatorKind::SocketIo,
            SimulatorKind::Mqtt,
            SimulatorKind::Tcp,
            SimulatorKind::Udp,
            SimulatorKind::OAuth,
            SimulatorKind::Grpc,
            SimulatorKind::Coap,
        ]
        .into_iter()
        .map(|kind| (kind, LocalServiceProfileDraft::for_kind(kind)))
        .collect();
        let industrial_profiles = default_industrial_simulator_profiles();
        let active_industrial_profiles = industrial_profiles
            .iter()
            .filter_map(|(protocol, profiles)| {
                profiles
                    .first()
                    .map(|profile| (protocol.clone(), profile.id.clone()))
            })
            .collect();
        Self {
            active_network_kind: 0,
            active_industrial_kind: 0,
            profiles,
            http_routes: vec![HttpRouteConfig {
                name: "Hello".to_string(),
                enabled: true,
                method: HttpRouteMethod::Get,
                path: "/api/hello".to_string(),
                response: HttpResponseConfig {
                    status: 200,
                    headers: vec![HttpHeaderConfig {
                        name: "content-type".to_string(),
                        value: "application/json".to_string(),
                        enabled: true,
                    }],
                    body: "{\"message\":\"Hello from Rustman\"}".to_string(),
                    delay_ms: 0,
                    ..Default::default()
                },
            }],
            industrial_points: default_industrial_simulator_points(),
            industrial_profiles,
            active_industrial_profiles,
        }
    }
}

impl LocalServicesDraft {
    pub fn normalized_industrial_profiles(
        &self,
    ) -> (
        HashMap<String, Vec<IndustrialSimulatorProfileDraft>>,
        HashMap<String, String>,
    ) {
        let defaults = default_industrial_simulator_profiles();
        let mut profiles = HashMap::new();
        let mut active = HashMap::new();

        for (protocol, default_profiles) in defaults {
            let mut protocol_profiles = self
                .industrial_profiles
                .get(&protocol)
                .filter(|profiles| !profiles.is_empty())
                .cloned()
                .unwrap_or(default_profiles);
            if protocol_profiles.len() == 1
                && protocol_profiles[0].id == format!("{protocol}-default")
            {
                if let Some(points) = self.industrial_points.get(&protocol) {
                    protocol_profiles[0].points.clone_from(points);
                }
            }
            for profile in &mut protocol_profiles {
                profile.protocol.clone_from(&protocol);
            }
            let selected = self
                .active_industrial_profiles
                .get(&protocol)
                .filter(|id| {
                    protocol_profiles
                        .iter()
                        .any(|profile| profile.id == id.as_str())
                })
                .cloned()
                .unwrap_or_else(|| protocol_profiles[0].id.clone());
            active.insert(protocol.clone(), selected);
            profiles.insert(protocol, protocol_profiles);
        }

        (profiles, active)
    }
}

pub fn default_industrial_simulator_profiles(
) -> HashMap<String, Vec<IndustrialSimulatorProfileDraft>> {
    [
        "modbus",
        "opcua",
        "ethernet-ip",
        "bacnet",
        "siemens-s7",
        "omron-fins",
        "mitsubishi-mc",
        "iec104",
        "dlt645",
    ]
    .into_iter()
    .map(|protocol| {
        (
            protocol.to_string(),
            vec![default_industrial_simulator_profile(protocol)],
        )
    })
    .collect()
}

pub fn default_industrial_simulator_profile(protocol: &str) -> IndustrialSimulatorProfileDraft {
    let mut settings = BTreeMap::from([("bind".to_string(), "127.0.0.1:0".to_string())]);
    match protocol {
        "modbus" => {
            settings.extend([
                ("memory_size".into(), "65536".into()),
                ("response_delay_ms".into(), "0".into()),
                ("reject_every".into(), String::new()),
            ]);
        }
        "opcua" => {
            settings.insert("endpoint_path".into(), "/".into());
        }
        "bacnet" => {
            settings.insert("device_instance".into(), "389001".into());
        }
        "siemens-s7" => {
            settings.extend([
                ("memory_size".into(), "65536".into()),
                ("max_connections".into(), "8".into()),
            ]);
        }
        "omron-fins" => {
            settings.extend([
                ("memory_words".into(), "65536".into()),
                ("max_connections".into(), "8".into()),
                ("server_node".into(), "1".into()),
                ("word_order".into(), "CDAB".into()),
            ]);
        }
        "mitsubishi-mc" => {
            settings.extend([
                ("memory_points".into(), "65536".into()),
                ("max_connections".into(), "8".into()),
            ]);
        }
        _ => {}
    }
    let points = default_industrial_simulator_points()
        .remove(protocol)
        .unwrap_or_default();
    IndustrialSimulatorProfileDraft {
        id: format!("{protocol}-default"),
        name: format!("Default {}", industrial_protocol_label(protocol)),
        protocol: protocol.to_string(),
        settings,
        points,
    }
}

fn industrial_protocol_label(protocol: &str) -> &'static str {
    match protocol {
        "modbus" => "Modbus",
        "opcua" => "OPC UA",
        "ethernet-ip" => "EtherNet/IP",
        "bacnet" => "BACnet/IP",
        "siemens-s7" => "Siemens S7",
        "omron-fins" => "Omron FINS",
        "mitsubishi-mc" => "Mitsubishi MC",
        "iec104" => "IEC 104",
        "dlt645" => "DL/T 645",
        _ => "Industrial",
    }
}

pub fn default_industrial_simulator_points() -> HashMap<String, Vec<IndustrialSimulatorPointDraft>>
{
    use IndustrialSimulatorPointDraft as Point;

    let mut points = HashMap::new();
    points.insert("dlt645".into(), [("000000000011", "2.75"), ("000000000012", "42.50")].into_iter().map(|(meter, value)| Point {
        simulation: Default::default(),
        id: format!("energy-{meter}"), device_id: meter.into(), name: format!("Meter {meter}"), target: format!("{meter}:00010000"),
        data_type: "float64".into(), value: value.into(), writable: false, enabled: true,
    }).collect());
    points.insert("iec104".into(), [
        ("single", "Single point", "1:100", "bool", "true"),
        ("scaled", "Scaled value", "1:101", "int16", "-42"),
        ("float", "Temperature", "1:102", "float32", "21.5"),
    ].into_iter().map(|(id,name,target,data_type,value)| Point {
        simulation: Default::default(),
        id:id.into(),device_id:"station".into(),name:name.into(),target:target.into(),
        data_type:data_type.into(),value:value.into(),writable:false,enabled:true,
    }).collect());
    points.insert(
        "modbus".into(),
        vec![
            Point {
                id: "temperature".into(),
                device_id: "1".into(),
                name: "Temperature".into(),
                target: "holding:100".into(),
                data_type: "uint16".into(),
                value: "215".into(),
                ..Point::default()
            },
            Point {
                id: "enabled".into(),
                device_id: "1".into(),
                name: "Enabled".into(),
                target: "coil:0".into(),
                data_type: "bool".into(),
                value: "true".into(),
                ..Point::default()
            },
            Point {
                id: "pressure".into(),
                device_id: "1".into(),
                name: "Pressure".into(),
                target: "input:100".into(),
                data_type: "uint16".into(),
                value: "1013".into(),
                writable: false,
                ..Point::default()
            },
            Point {
                id: "line-speed".into(),
                device_id: "2".into(),
                name: "Line speed".into(),
                target: "holding:100".into(),
                data_type: "uint16".into(),
                value: "125".into(),
                ..Point::default()
            },
        ],
    );
    points.insert(
        "opcua".into(),
        standard_points(
            "server",
            [
                (
                    "temperature",
                    "Temperature",
                    "temperature",
                    "double",
                    "21.5",
                ),
                ("pressure", "Pressure", "pressure", "double", "101.3"),
                ("counter", "Counter", "counter", "uint64", "0"),
                ("enabled", "Enabled", "enabled", "bool", "true"),
                (
                    "message",
                    "Message",
                    "message",
                    "string",
                    "Rustman OPC UA simulator",
                ),
            ],
        ),
    );
    points.insert(
        "ethernet-ip".into(),
        standard_points(
            "controller",
            [
                ("counter", "Counter", "Counter", "dint", "0"),
                ("enabled", "Enabled", "Enabled", "bool", "true"),
                ("temperature", "Temperature", "Temperature", "real", "21.5"),
                ("pressure", "Pressure", "Pressure", "real", "101.3"),
                (
                    "message",
                    "Message",
                    "Message",
                    "string",
                    "Rustman EtherNet/IP simulator",
                ),
            ],
        ),
    );
    points.insert(
        "bacnet".into(),
        standard_points(
            "device",
            [
                (
                    "temperature",
                    "Temperature",
                    "analog-value:1/present-value",
                    "real",
                    "21.5",
                ),
                (
                    "pressure",
                    "Pressure",
                    "analog-value:2/present-value",
                    "real",
                    "101.3",
                ),
                (
                    "enabled",
                    "Enabled",
                    "binary-value:1/present-value",
                    "bool",
                    "true",
                ),
                (
                    "counter",
                    "Counter",
                    "integer-value:1/present-value",
                    "int32",
                    "0",
                ),
                (
                    "message",
                    "Message",
                    "character-string-value:1/present-value",
                    "string",
                    "Rustman BACnet/IP simulator",
                ),
            ],
        ),
    );
    points.insert(
        "siemens-s7".into(),
        standard_points(
            "plc",
            [
                ("enabled", "Enabled", "DB1.DBX0.0", "bool", "true"),
                ("batch", "Batch", "DB1.DBB1", "byte", "42"),
                ("setpoint", "Setpoint", "DB1.DBW2", "uint16", "1234"),
                ("temperature", "Temperature", "DB1.DBD4", "float32", "21.5"),
                ("counter", "Counter", "DB1.DBD8", "uint32", "100"),
            ],
        ),
    );
    points.insert(
        "omron-fins".into(),
        standard_points(
            "plc",
            [
                ("setpoint", "Setpoint", "D100", "uint16", "1234"),
                ("counter", "Counter", "D102", "int32", "-900"),
                ("temperature", "Temperature", "D104", "float32", "21.5"),
                ("enabled", "Enabled", "CIO0.1", "bool", "true"),
                ("alarm", "Alarm", "W10.3", "bool", "true"),
            ],
        ),
    );
    points.insert(
        "mitsubishi-mc".into(),
        standard_points(
            "plc",
            [
                ("setpoint", "Setpoint", "D100", "uint16", "1234"),
                ("counter", "Counter", "D102", "uint32", "287454020"),
                ("temperature", "Temperature", "D104", "float32", "21.5"),
                ("enabled", "Enabled", "M0", "bool", "true"),
                ("input", "Input", "X10", "bool", "true"),
            ],
        ),
    );
    points
}

fn standard_points<const N: usize>(
    device_id: &str,
    rows: [(&str, &str, &str, &str, &str); N],
) -> Vec<IndustrialSimulatorPointDraft> {
    rows.into_iter()
        .map(
            |(id, name, target, data_type, value)| IndustrialSimulatorPointDraft {
                simulation: Default::default(),
                id: id.into(),
                device_id: device_id.into(),
                name: name.into(),
                target: target.into(),
                data_type: data_type.into(),
                value: value.into(),
                writable: true,
                enabled: true,
            },
        )
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphqlHeaderDraft {
    pub key: String,
    pub value: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphqlDraft {
    pub request_id: Option<String>,
    pub title: String,
    pub url: String,
    pub query: String,
    pub variables: String,
    pub operation_name: String,
    pub headers: Vec<GraphqlHeaderDraft>,
    pub auth_enabled: bool,
    pub auth_type: String,
    pub auth_username: String,
}

impl Default for GraphqlDraft {
    fn default() -> Self {
        Self {
            request_id: None,
            title: "Untitled GraphQL Request".to_string(),
            url: String::new(),
            query: String::new(),
            variables: String::new(),
            operation_name: String::new(),
            headers: Vec::new(),
            auth_enabled: true,
            auth_type: "None".to_string(),
            auth_username: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedGraphqlWorkspace {
    pub request_ids: Vec<String>,
    pub active_request_id: Option<String>,
}

impl PersistedGraphqlWorkspace {
    pub fn runtime_drafts(&self) -> (Vec<GraphqlDraft>, usize) {
        if self.request_ids.is_empty() {
            return (vec![GraphqlDraft::default()], 0);
        }
        let drafts = self
            .request_ids
            .iter()
            .map(|request_id| GraphqlDraft {
                request_id: Some(request_id.clone()),
                ..GraphqlDraft::default()
            })
            .collect::<Vec<_>>();
        let active_index = self
            .active_request_id
            .as_ref()
            .and_then(|active| self.request_ids.iter().position(|id| id == active))
            .unwrap_or(0);
        (drafts, active_index)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceDraft {
    #[serde(default, skip_serializing_if = "industrial_connections::IndustrialConnectionsDraft::is_default")]
    pub industrial_connections: industrial_connections::IndustrialConnectionsDraft,
    pub opcua_security: BTreeMap<String, String>,
    pub industrial_point_lists: Vec<rustman_iot_application::PointList>,
    pub bacnet_workspace: rustman_iot_application::BacnetWorkspaceDraft,
    pub iec104_workspace: rustman_iot_application::Iec104WorkspaceDraft,
    pub dlt645_workspace: rustman_iot_application::Dlt645WorkspaceDraft,
    #[serde(default, skip_serializing_if = "rustman_iot_application::snmp::SnmpWorkspaceDraft::is_default")]
    pub snmp_workspace: rustman_iot_application::snmp::SnmpWorkspaceDraft,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snmp_agent: Option<rustman_iot_api::snmp::service::SnmpAgentDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snmp_receiver: Option<rustman_iot_api::snmp::notification::SnmpReceiverDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snmp_sender: Option<rustman_iot_application::snmp_notification::NotificationDraft>,
    pub opcua_monitor_groups: Vec<monitoring::MonitorDraft>,
    #[serde(default)]
    pub modbus_serial: BTreeMap<String, String>,
    pub grpc_request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial_request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coap_request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nats_request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redis_request_id: Option<String>,
    pub active_module: usize,
    pub right_sidebar_tab: usize,
    pub request_pane_tab: usize,
    pub response_pane_tab: usize,
    pub graphql_tab: usize,
    pub graphql_response_tab: usize,
    pub realtime_mode: usize,
    pub realtime_tab: usize,
    pub industrial_mode: usize,
    pub local_services_category: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-CN")]
    SimplifiedChinese,
    #[serde(rename = "de")]
    German,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiSettingsDraft {
    pub language: Language,
    // The exact-round-trip reader must still accept workspaces saved before this toggle.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip_update_check: bool,
    pub background: String,
    pub accent: String,
    pub expand_navigation: bool,
    pub sidebar_on_left: bool,
}

impl Default for GuiSettingsDraft {
    fn default() -> Self {
        Self {
            language: Language::default(),
            skip_update_check: false,
            background: "Dark".to_string(),
            accent: "Cyan".to_string(),
            expand_navigation: false,
            sidebar_on_left: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedRealtimeState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tcp_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub udp_request_id: Option<String>,
    pub sse_request_id: Option<String>,
    pub socketio_request_id: Option<String>,
    pub mqtt_request_id: Option<String>,
    pub mqtt_log_tabs: Vec<String>,
    pub mqtt_active_sub: usize,
    pub mqtt_active_log: usize,
}

impl Default for PersistedRealtimeState {
    fn default() -> Self {
        Self::from_runtime(&RealtimeDrafts::default())
    }
}

impl PersistedRealtimeState {
    pub fn from_runtime(drafts: &RealtimeDrafts) -> Self {
        Self {
            tcp_request_id: None,
            udp_request_id: None,
            sse_request_id: drafts.sse_request_id.clone(),
            socketio_request_id: drafts.socketio_request_id.clone(),
            mqtt_request_id: drafts.mqtt_request_id.clone(),
            mqtt_log_tabs: drafts.mqtt_log_tabs.clone(),
            mqtt_active_sub: drafts.mqtt_active_sub,
            mqtt_active_log: drafts.mqtt_active_log,
        }
    }

    pub fn apply_to(&self, drafts: &mut RealtimeDrafts) {
        drafts.sse_request_id = self.sse_request_id.clone();
        drafts.socketio_request_id = self.socketio_request_id.clone();
        drafts.mqtt_request_id = self.mqtt_request_id.clone();
        drafts.mqtt_log_tabs = self.mqtt_log_tabs.clone();
        drafts.mqtt_active_sub = self.mqtt_active_sub;
        drafts.mqtt_active_log = self
            .mqtt_active_log
            .min(drafts.mqtt_log_tabs.len().saturating_sub(1));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiSessionData {
    pub version: u32,
    pub workspace: WorkspaceDraft,
    pub rest_variables: HashMap<String, Vec<KeyValueItem>>,
    pub websocket_protocols: HashMap<String, Vec<WebSocketProtocolDraft>>,
    pub graphql: PersistedGraphqlWorkspace,
    pub realtime: PersistedRealtimeState,
    #[serde(
        default,
        skip_serializing_if = "rustman_application::sockets::SocketDraft::is_default"
    )]
    pub tcp: rustman_application::sockets::SocketDraft,
    #[serde(
        default,
        skip_serializing_if = "rustman_application::sockets::SocketDraft::is_default"
    )]
    pub udp: rustman_application::sockets::SocketDraft,
    pub local_services: LocalServicesDraft,
    pub settings: GuiSettingsDraft,
}

impl Default for GuiSessionData {
    fn default() -> Self {
        Self {
            version: GUI_SESSION_VERSION,
            workspace: WorkspaceDraft::default(),
            rest_variables: HashMap::new(),
            websocket_protocols: HashMap::new(),
            graphql: PersistedGraphqlWorkspace::default(),
            realtime: PersistedRealtimeState::default(),
            tcp: Default::default(),
            udp: Default::default(),
            local_services: LocalServicesDraft::default(),
            settings: GuiSettingsDraft::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSocketProtocolDraft {
    pub value: String,
    pub enabled: bool,
}
