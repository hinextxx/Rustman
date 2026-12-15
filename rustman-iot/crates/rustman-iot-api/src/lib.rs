use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
pub mod simulation;

mod serial;
pub mod bacnet;
pub mod iec104;
pub mod dlt645;
pub mod snmp;
pub use serial::{SerialParity, SerialSettings};
mod monitoring;
pub use monitoring::{
    monitor_group_name, OpcUaMonitorGroup, MAX_MONITOR_GROUPS, MAX_MONITOR_POINTS,
};

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProtocolId {
    ModbusTcp,
    ModbusRtu,
    OpcUa,
    EthernetIp,
    BacnetIp,
    SiemensS7,
    OmronFins,
    MitsubishiMc,
    Iec104,
    Dlt645,
    Snmp,
}

impl fmt::Display for ProtocolId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = match self {
            Self::ModbusTcp => "modbus-tcp",
            Self::ModbusRtu => "modbus-rtu",
            Self::OpcUa => "opc-ua",
            Self::EthernetIp => "ethernet-ip",
            Self::BacnetIp => "bacnet-ip",
            Self::SiemensS7 => "siemens-s7",
            Self::OmronFins => "omron-fins",
            Self::MitsubishiMc => "mitsubishi-mc",
            Self::Iec104 => "iec104",
            Self::Dlt645 => "dlt645-2007",
            Self::Snmp => "snmp",
        };
        formatter.write_str(value)
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let options = self.options.iter().map(|(key, value)| {
            (key, if key == "snmp_v2c" { "[redacted]" } else { value.as_str() })
        }).collect::<BTreeMap<_, _>>();
        formatter.debug_struct("Endpoint").field("host", &self.host).field("port", &self.port)
            .field("options", &options).finish()
    }
}

impl Endpoint {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            options: BTreeMap::new(),
        }
    }

    pub fn authority(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ConnectionOptions {
    pub endpoint: Endpoint,
    #[serde(with = "duration_millis")]
    pub timeout: Duration,
}

impl ConnectionOptions {
    pub fn new(endpoint: Endpoint, timeout: Duration) -> Self {
        Self { endpoint, timeout }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum DataValue {
    Boolean(bool),
    Unsigned(u64),
    Signed(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<Self>),
    Object(BTreeMap<String, Self>),
    Null,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    Read,
    Write,
    Subscribe,
    Unsubscribe,
    Discover,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimulatorEventKind {
    ConnectionOpened,
    ConnectionClosed,
    Request,
    Response,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulatorEvent {
    pub sequence: u64,
    pub timestamp_unix_ms: u64,
    pub protocol: ProtocolId,
    pub kind: SimulatorEventKind,
    #[serde(default)]
    pub peer: Option<String>,
    #[serde(default)]
    pub operation: Option<OperationKind>,
    #[serde(default)]
    pub target: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub value: Option<DataValue>,
    #[serde(default)]
    pub raw: Vec<u8>,
    #[serde(default)]
    pub raw_truncated: bool,
}

impl SimulatorEvent {
    pub fn new(protocol: ProtocolId, kind: SimulatorEventKind, summary: impl Into<String>) -> Self {
        Self {
            sequence: 0,
            timestamp_unix_ms: 0,
            protocol,
            kind,
            peer: None,
            operation: None,
            target: None,
            summary: summary.into(),
            value: None,
            raw: Vec::new(),
            raw_truncated: false,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimulatorPointAccess {
    ReadOnly,
    ReadWrite,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulatorDataPoint {
    pub id: String,
    pub device_id: String,
    pub name: String,
    pub target: String,
    pub data_type: String,
    pub value: DataValue,
    pub access: SimulatorPointAccess,
    #[serde(default)]
    pub simulation: simulation::SimulationRule,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub options: BTreeMap<String, DataValue>,
}

impl SimulatorDataPoint {
    pub fn new(
        id: impl Into<String>,
        device_id: impl Into<String>,
        name: impl Into<String>,
        target: impl Into<String>,
        data_type: impl Into<String>,
        value: DataValue,
        access: SimulatorPointAccess,
    ) -> Self {
        Self {
            id: id.into(),
            device_id: device_id.into(),
            name: name.into(),
            target: target.into(),
            data_type: data_type.into(),
            value,
            access,
            simulation: simulation::SimulationRule::Static,
            enabled: true,
            options: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulatorDevice {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub options: BTreeMap<String, DataValue>,
}

impl SimulatorDevice {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            enabled: true,
            options: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulatorProfile {
    pub protocol: ProtocolId,
    pub bind: String,
    #[serde(default)]
    pub options: BTreeMap<String, DataValue>,
    #[serde(default)]
    pub devices: Vec<SimulatorDevice>,
    #[serde(default)]
    pub points: Vec<SimulatorDataPoint>,
}

impl SimulatorProfile {
    pub fn new(protocol: ProtocolId, bind: impl Into<String>) -> Self {
        Self {
            protocol,
            bind: bind.into(),
            options: BTreeMap::new(),
            devices: Vec::new(),
            points: Vec::new(),
        }
    }

    /// Validates identifiers and references shared by every simulator backend.
    ///
    /// Protocol adapters remain responsible for validating target syntax and values.
    ///
    /// # Errors
    ///
    /// Returns a descriptive error when the profile has invalid or duplicate identifiers,
    /// missing device references, or no enabled data points.
    pub fn validate(&self) -> Result<(), String> {
        if self.bind.trim().is_empty() {
            return Err("simulator bind address cannot be empty".into());
        }
        let mut device_ids = std::collections::BTreeSet::new();
        for device in &self.devices {
            if device.id.trim().is_empty() {
                return Err("simulator device id cannot be empty".into());
            }
            if device.name.trim().is_empty() {
                return Err(format!("simulator device '{}' needs a name", device.id));
            }
            if !device_ids.insert(device.id.as_str()) {
                return Err(format!("duplicate simulator device id '{}'", device.id));
            }
        }

        let mut point_ids = std::collections::BTreeSet::new();
        for point in &self.points {
            if point.id.trim().is_empty() {
                return Err("simulator point id cannot be empty".into());
            }
            if !point_ids.insert(point.id.as_str()) {
                return Err(format!("duplicate simulator point id '{}'", point.id));
            }
            if point.name.trim().is_empty() {
                return Err(format!("simulator point '{}' needs a name", point.id));
            }
            if point.target.trim().is_empty() {
                return Err(format!("simulator point '{}' needs a target", point.id));
            }
            if point.data_type.trim().is_empty() {
                return Err(format!("simulator point '{}' needs a data type", point.id));
            }
            if !point.device_id.is_empty() && !device_ids.contains(point.device_id.as_str()) {
                return Err(format!(
                    "simulator point '{}' references unknown device '{}'",
                    point.id, point.device_id
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperationRequest {
    pub operation: OperationKind,
    pub target: String,
    #[serde(default)]
    pub quantity: Option<u32>,
    #[serde(default)]
    pub value: Option<DataValue>,
    #[serde(default)]
    pub options: BTreeMap<String, DataValue>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperationResponse {
    pub value: DataValue,
    #[serde(default)]
    pub diagnostics: Vec<DiagnosticEvent>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticEvent {
    pub direction: DiagnosticDirection,
    pub summary: String,
    #[serde(default)]
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticDirection {
    Request,
    Response,
    Event,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackendRequest {
    pub id: u64,
    pub command: BackendCommand,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum BackendCommand {
    ListProtocols,
    Connect {
        protocol: ProtocolId,
        options: ConnectionOptions,
    },
    Execute {
        session_id: SessionId,
        request: OperationRequest,
    },
    Disconnect {
        session_id: SessionId,
    },
    StartSimulator {
        protocol: ProtocolId,
        bind: String,
        #[serde(default)]
        options: BTreeMap<String, DataValue>,
    },
    StartConfiguredSimulator {
        profile: SimulatorProfile,
    },
    StartSnmpAgent {
        config: snmp::service::SnmpAgentStart,
    },
    UpdateSnmpAgentValue {
        simulator_id: String,
        oid: String,
        value: snmp::service::SnmpAgentValue,
    },
    GetSnmpAgentPoints {
        simulator_id: String,
    },
    StartSnmpReceiver {
        config: snmp::notification::SnmpReceiverStart,
    },
    GetSnmpNotifications {
        receiver_id: String,
        after_sequence: u64,
    },
    StopSnmpReceiver {
        receiver_id: String,
    },
    SendSnmpNotification {
        config: snmp::notification::SnmpNotificationSend,
    },
    StopSimulator {
        simulator_id: String,
    },
    GetSimulationSnapshot {
        simulator_id: String,
    },
    ControlSimulation {
        simulator_id: String,
        control: simulation::SimulationControl,
    },
    ListSimulatorEvents {
        simulator_id: String,
        #[serde(default)]
        after_sequence: u64,
        #[serde(default = "default_simulator_event_limit")]
        limit: usize,
    },
    ListSimulators,
}

const fn default_simulator_event_limit() -> usize {
    100
}

const fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackendResponse {
    pub id: u64,
    pub outcome: BackendOutcome,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", content = "data", rename_all = "snake_case")]
pub enum BackendOutcome {
    Ok(BackendResult),
    Error(BackendFailure),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", content = "data", rename_all = "snake_case")]
pub enum BackendResult {
    Protocols(Vec<ProtocolId>),
    Connected { session_id: SessionId },
    Operation(OperationResponse),
    Disconnected,
    SimulatorStarted(SimulatorInfo),
    SnmpAgentPoints(Vec<snmp::service::SnmpAgentPoint>),
    SnmpAgentValueUpdated,
    SnmpReceiverStarted { receiver_id: String, bind: std::net::SocketAddr },
    SnmpNotifications(snmp::notification::SnmpNotificationSnapshot),
    SnmpReceiverStopped,
    SnmpNotificationSent(snmp::notification::SnmpSendOutcome),
    SimulatorStopped,
    SimulationSnapshot(simulation::SimulationSnapshot),
    SimulationStaticOnly { reason: String },
    SimulationControlled(simulation::SimulationControlResult),
    SimulatorEvents(Vec<SimulatorEvent>),
    Simulators(Vec<SimulatorInfo>),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimulatorInfo {
    pub id: String,
    pub protocol: ProtocolId,
    pub endpoint: Endpoint,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BackendFailure {
    pub kind: BackendFailureKind,
    pub message: String,
}

impl BackendFailure {
    pub fn new(kind: BackendFailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendFailureKind {
    TransientConnection,
    InvalidRequest,
    UnsupportedProtocol,
    Connection,
    Operation,
    Timeout,
    SessionUnavailable,
    SimulatorUnavailable,
    Internal,
}

mod duration_millis {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(duration.as_millis().try_into().unwrap_or(u64::MAX))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        u64::deserialize(deserializer).map(Duration::from_millis)
    }
}
