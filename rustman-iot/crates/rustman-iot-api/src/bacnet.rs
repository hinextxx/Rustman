//! Typed `BACnet` workspace commands. No transport or UI dependencies.
use crate::{DataValue, OperationKind, OperationRequest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_PROPERTIES: usize = 32;
pub const MAX_SUBSCRIPTIONS: usize = 16;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum BacnetCommand {
    Discover {
        low: u32,
        high: u32,
        window_ms: u64,
        lan_scope: bool,
    },
    Browse {
        device: u32,
        start: u32,
    },
    ReadProperties {
        targets: Vec<String>,
        sequential: bool,
    },
    Subscribe {
        target: String,
        lifetime: u32,
        renew: bool,
    },
    Unsubscribe {
        target: String,
    },
    Notifications,
}

impl BacnetCommand {
    /// Encodes a validated workspace command for the existing daemon boundary.
    ///
    /// # Errors
    /// Returns an error for excessive or invalid bounds.
    pub fn request(&self) -> Result<OperationRequest, String> {
        self.validate()?;
        Ok(OperationRequest {
            operation: OperationKind::Discover,
            target: "bacnet-workspace".into(),
            quantity: None,
            value: None,
            options: BTreeMap::from([(
                "bacnet_command".into(),
                DataValue::Text(serde_json::to_string(self).map_err(|e| e.to_string())?),
            )]),
        })
    }

    /// Checks limits before any network traffic is emitted.
    ///
    /// # Errors
    /// Returns a validation error for invalid bounds or targets.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Discover {
                low,
                high,
                window_ms,
                ..
            } if low > high || *high > 4_194_302 || !(100..=3000).contains(window_ms) => {
                Err("Discovery needs a valid instance range and a 100..3000 ms window".into())
            }
            Self::Browse { device, start } if *device > 4_194_302 || *start == 0 => {
                Err("Browse needs a device instance and a 1-based object-list index".into())
            }
            Self::ReadProperties { targets, .. }
                if targets.is_empty() || targets.len() > MAX_PROPERTIES =>
            {
                Err("Read 1..32 properties at a time".into())
            }
            Self::ReadProperties { targets, .. } => {
                targets.iter().try_for_each(|t| validate_target(t))
            }
            Self::Subscribe {
                target, lifetime, ..
            } => {
                if !(2..=3600).contains(lifetime) {
                    return Err("COV lifetime must be 2..3600 seconds".into());
                }
                validate_target(target)
            }
            Self::Unsubscribe { target } => validate_target(target),
            _ => Ok(()),
        }
    }
}

fn validate_target(target: &str) -> Result<(), String> {
    if target.is_empty() || target.len() > 256 || !target.contains('/') {
        Err("Use object-type:instance/property (maximum 256 characters)".into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct BacnetProperty {
    pub target: String,
    pub value: Option<DataValue>,
    pub error: Option<String>,
    pub received_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BacnetDevice {
    pub instance: u32,
    pub host: String,
    pub port: u16,
    pub vendor: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BacnetLease {
    pub target: String,
    pub state: String,
    pub process_id: u32,
    pub requested_lifetime_s: u32,
    pub automatic_renewal: bool,
    /// Local estimate for non-renewing leases only, not a remote expiry guarantee.
    pub remaining_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct BacnetReply {
    pub message: String,
    pub devices: Vec<BacnetDevice>,
    pub properties: Vec<BacnetProperty>,
    pub leases: Vec<BacnetLease>,
    pub next_index: Option<u32>,
}

impl BacnetReply {
    /// Encodes the typed reply without changing the shared daemon envelope.
    ///
    /// # Errors
    /// Returns serialization errors or rejects oversized responses.
    pub fn value(&self) -> Result<DataValue, String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        if text.len() > 256 * 1024 {
            return Err("BACnet reply exceeds 256 KiB".into());
        }
        Ok(DataValue::Text(text))
    }

    /// Decodes a bounded daemon reply.
    ///
    /// # Errors
    /// Returns an error for invalid or oversized messages.
    pub fn decode(value: &DataValue) -> Result<Self, String> {
        match value {
            DataValue::Text(text) if text.len() <= 256 * 1024 => {
                serde_json::from_str(text).map_err(|e| e.to_string())
            }
            _ => Err("Invalid BACnet workspace reply".into()),
        }
    }
}
