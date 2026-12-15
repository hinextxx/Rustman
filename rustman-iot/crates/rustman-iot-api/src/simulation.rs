//! Serializable local simulation intent, never remote client operations.
use serde::{Deserialize, Serialize};

use crate::DataValue;

pub const MAX_SIMULATION_POINTS: usize = 256;
pub const MAX_SEQUENCE_VALUES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimulationRuleKind {
    Static,
    Ramp,
    Toggle,
    Sequence,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulationTypeCapability {
    pub data_type: String,
    pub rules: Vec<SimulationRuleKind>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulationCapabilities {
    pub types: Vec<SimulationTypeCapability>,
    pub minimum_interval_ms: u64,
    pub observed_values: bool,
    /// The local update enters the protocol's native notification path.
    /// This is not an acknowledgment from every connected subscriber.
    pub native_notifications: bool,
}

impl SimulationCapabilities {
    pub fn for_id(protocol: &crate::ProtocolId) -> Option<Self> {
        use crate::ProtocolId;
        Self::for_protocol(match protocol {
            ProtocolId::ModbusTcp | ProtocolId::ModbusRtu => "modbus",
            ProtocolId::OpcUa => "opcua",
            ProtocolId::Iec104 => "iec104",
            ProtocolId::OmronFins => "omron-fins",
            ProtocolId::MitsubishiMc => "mitsubishi-mc",
            ProtocolId::BacnetIp => "bacnet",
            ProtocolId::Dlt645 => "dlt645",
            ProtocolId::SiemensS7 => "siemens-s7",
            ProtocolId::EthernetIp => "ethernet-ip",
            ProtocolId::Snmp => return None,
        })
    }

    /// Shared qualified contract for built-in local simulators and definition editors.
    pub fn for_protocol(protocol: &str) -> Option<Self> {
        use SimulationRuleKind::{Ramp, Sequence, Static, Toggle};
        if protocol == "dlt645" {
            return Some(Self { types: vec![
                SimulationTypeCapability { data_type: "float64".into(), rules: vec![Static, Ramp] },
                SimulationTypeCapability { data_type: "bytes".into(), rules: vec![Static] },
            ], minimum_interval_ms: 500, observed_values: true, native_notifications: false });
        }
        let (numeric, minimum_interval_ms, observed_values, native_notifications):
            (&[&str], u64, bool, bool) = match protocol {
            "modbus" | "omron-fins" | "mitsubishi-mc" => (&["uint16", "int16", "uint32", "int32", "uint64", "int64", "float32", "float64"], 100, true, false),
            "opcua" => (&["sbyte", "byte", "int16", "uint16", "int32", "uint32", "int64", "uint64", "float", "double"], 100, true, true),
            "iec104" => (&["double-point", "int16", "float32"], 500, false, true),
            "bacnet" => (&["real", "int32"], 100, true, false),
            _ => return None,
        };
        let mut types = vec![SimulationTypeCapability {
            data_type: "bool".into(), rules: vec![Static, Toggle, Sequence],
        }];
        types.extend(numeric.iter().map(|data_type| SimulationTypeCapability {
            data_type: (*data_type).into(), rules: vec![Static, Ramp, Sequence],
        }));
        if protocol == "opcua" {
            types.extend(["string", "bytes"].map(|data_type| SimulationTypeCapability {
                data_type: data_type.into(), rules: vec![Static],
            }));
        }
        if matches!(protocol, "omron-fins" | "mitsubishi-mc") {
            types.push(SimulationTypeCapability { data_type: "bytes".into(), rules: vec![Static] });
        }
        if protocol == "bacnet" {
            types.push(SimulationTypeCapability { data_type: "string".into(), rules: vec![Static] });
        }
        Some(Self { types, minimum_interval_ms, observed_values, native_notifications })
    }

    pub fn supports(&self, data_type: &str, rule: &SimulationRule) -> bool {
        self.types.iter().any(|kind| {
            kind.data_type == data_type && kind.rules.contains(&rule.kind())
        }) && rule.interval_ms().is_none_or(|ms| ms >= self.minimum_interval_ms)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimulationUpdateOutcome {
    Applied,
    Rejected,
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulationNativeMetadata {
    pub quality: Option<String>,
    pub source_unix_ms: Option<i64>,
    pub server_unix_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SimulationObservation {
    pub value: DataValue,
    pub native: Option<SimulationNativeMetadata>,
}

impl From<DataValue> for SimulationObservation {
    fn from(value: DataValue) -> Self {
        Self { value, native: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum SimulationRule {
    #[default]
    Static,
    Ramp {
        interval_ms: u64,
        decreasing: bool,
        step: String,
        minimum: String,
        maximum: String,
        wrap: bool,
    },
    Toggle {
        interval_ms: u64,
    },
    Sequence {
        interval_ms: u64,
        values: Vec<String>,
        repeat: bool,
    },
}

impl SimulationRule {
    pub fn kind(&self) -> SimulationRuleKind {
        match self {
            Self::Static => SimulationRuleKind::Static,
            Self::Ramp { .. } => SimulationRuleKind::Ramp,
            Self::Toggle { .. } => SimulationRuleKind::Toggle,
            Self::Sequence { .. } => SimulationRuleKind::Sequence,
        }
    }

    pub fn interval_ms(&self) -> Option<u64> {
        match self {
            Self::Static => None,
            Self::Ramp { interval_ms, .. }
            | Self::Toggle { interval_ms }
            | Self::Sequence { interval_ms, .. } => Some(*interval_ms),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimulationPhase {
    Ready,
    Running,
    Paused,
    Completed,
    Faulted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SimulationAction {
    Start,
    Pause,
    Resume,
    Reset,
    SetValue { value: DataValue },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulationControl {
    pub instance_id: String,
    pub revision: u64,
    pub point_ids: Vec<String>,
    pub action: SimulationAction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulationPointSnapshot {
    pub point_id: String,
    pub phase: SimulationPhase,
    pub last_applied: Option<DataValue>,
    pub observed: Option<DataValue>,
    pub observed_unix_ms: Option<u64>,
    pub applied_unix_ms: Option<u64>,
    pub update_outcome: Option<SimulationUpdateOutcome>,
    pub observed_native: Option<SimulationNativeMetadata>,
    pub error: Option<String>,
    pub skipped: u64,
}

impl SimulationPointSnapshot {
    /// Age of the local observation, not the protocol's source timestamp.
    pub fn observation_age_ms(&self, now_unix_ms: u64) -> Option<u64> {
        self.observed_unix_ms.map(|time| now_unix_ms.saturating_sub(time))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulationSnapshot {
    pub instance_id: String,
    pub capabilities: SimulationCapabilities,
    /// Control revision, not the changing live-sample counter.
    pub revision: u64,
    pub requires_restart: bool,
    pub points: Vec<SimulationPointSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulationControlResult {
    pub snapshot: SimulationSnapshot,
    pub failures: Vec<(String, String)>,
}
