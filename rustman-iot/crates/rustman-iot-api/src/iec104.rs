//! Experimental IEC 104 contracts, independent of the upstream stack.
use crate::{DataValue, OperationKind, OperationRequest};
use serde::{Deserialize, Serialize};

pub const MAX_POINTS: usize = 256;
pub const MAX_EVENTS: usize = 128;
pub const SUPPORT_NOTICE: &str = "Experimental IEC104 / TCP: trusted lab peers only. Read-only by default; direct controls require explicit enablement. No TLS, select-before-operate, automatic reconnect, pause/resume or raw frames. Upstream acknowledgment and malformed-frame limitations remain.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Iec104StationUpdate {
    pub target: String,
    pub value: DataValue,
    pub quality: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Iec104Command {
    Snapshot,
    Interrogate,
    Control(Iec104Control),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Iec104Control {
    Single { ioa: u32, value: bool },
    Double { ioa: u32, value: u8 },
    FloatSetpoint { ioa: u32, value: f32 },
}

impl Iec104Control {
    pub fn ioa(&self) -> u32 {
        match self {
            Self::Single { ioa, .. }
            | Self::Double { ioa, .. }
            | Self::FloatSetpoint { ioa, .. } => *ioa,
        }
    }
    /// Checks the admitted direct-control subset before any network traffic.
    /// # Errors
    /// Rejects invalid IOAs, double-point states and non-finite setpoints.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=0xff_ffff).contains(&self.ioa()) {
            return Err("Control IOA must be 1..16777215".into());
        }
        match self {
            Self::Double { value, .. } if !matches!(value, 1 | 2) => {
                Err("Double commands accept 1 (Off) or 2 (On)".into())
            }
            Self::FloatSetpoint { value, .. } if !value.is_finite() => {
                Err("Setpoint must be finite float32".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Iec104LinkState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Disconnecting,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Iec104OperationState {
    #[default]
    Idle,
    Pending,
    Confirmed,
    Completed,
    Rejected,
    TimedOut,
    UnknownOutcome,
    ConfirmedUnverified,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Iec104Event {
    pub sequence: u64,
    pub received_ms: u64,
    pub message: String,
}

impl Iec104Command {
    pub fn request(&self) -> OperationRequest {
        OperationRequest {
            operation: if matches!(self, Self::Control(_)) {
                OperationKind::Write
            } else {
                OperationKind::Read
            },
            target: match self {
                Self::Snapshot => "iec104:snapshot",
                Self::Interrogate => "iec104:interrogate",
                Self::Control(_) => "iec104:control",
            }
            .into(),
            quantity: None,
            value: match self {
                Self::Control(control) => serde_json::to_string(control).ok().map(DataValue::Text),
                _ => None,
            },
            options: std::collections::BTreeMap::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Iec104Point {
    pub common_address: u16,
    pub ioa: u32,
    pub type_name: String,
    pub value: DataValue,
    pub quality: String,
    pub cause: String,
    pub received_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Iec104Snapshot {
    pub link: Iec104LinkState,
    pub controls_enabled: bool,
    pub operation: Iec104OperationState,
    pub message: String,
    pub points: Vec<Iec104Point>,
    pub events: Vec<Iec104Event>,
    pub event_sequence: u64,
    pub events_discarded: u64,
    pub received_asdus: u64,
    pub unsupported_asdus: u64,
}

impl Iec104Snapshot {
    pub fn connected(&self) -> bool {
        self.link == Iec104LinkState::Connected
    }
    /// Encodes a typed snapshot for the daemon boundary.
    /// # Errors
    /// Returns a serialization error if the snapshot cannot be represented.
    pub fn to_value(&self) -> Result<DataValue, String> {
        serde_json::to_string(self)
            .map(DataValue::Text)
            .map_err(|e| e.to_string())
    }

    /// Decodes a daemon response without interpreting protocol bytes.
    /// # Errors
    /// Returns an error for an unexpected value type or malformed document.
    pub fn from_value(value: &DataValue) -> Result<Self, String> {
        let DataValue::Text(json) = value else {
            return Err("Invalid IEC 104 snapshot".into());
        };
        serde_json::from_str(json).map_err(|e| e.to_string())
    }
}
