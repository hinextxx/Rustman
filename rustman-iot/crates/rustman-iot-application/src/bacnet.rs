//! Persisted `BACnet` property definitions and object-browser selection policy.
use rustman_iot_api::{bacnet::BacnetCommand, DataValue};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BacnetWorkspaceDraft {
    pub local_interface: String,
    pub local_port: u16,
    pub device: u32,
    pub properties: Vec<String>,
}
impl Default for BacnetWorkspaceDraft {
    fn default() -> Self {
        Self {
            local_interface: "127.0.0.1".into(),
            local_port: 0,
            device: 389_001,
            properties: Vec::new(),
        }
    }
}
impl BacnetWorkspaceDraft {
    /// Validates persisted definitions; no live subscription state is stored.
    ///
    /// # Errors
    /// Returns an error for invalid interface, device or property limits.
    pub fn validate(&self) -> Result<(), String> {
        self.local_interface
            .parse::<std::net::Ipv4Addr>()
            .map_err(|_| "Local interface must be an IPv4 address")?;
        if self.device > 4_194_302 {
            return Err("Invalid BACnet device instance".into());
        }
        if !self.properties.is_empty() {
            BacnetCommand::ReadProperties {
                targets: self.properties.clone(),
                sequential: false,
            }
            .validate()?;
        }
        Ok(())
    }
}

/// Resolves an object-list row to an editable property target.
pub fn bacnet_object_target(value: &DataValue) -> Option<String> {
    let DataValue::Object(object) = value else {
        return None;
    };
    let DataValue::Unsigned(kind) = object.get("object_type")? else {
        return None;
    };
    let DataValue::Unsigned(instance) = object.get("instance")? else {
        return None;
    };
    if *kind > 1023 || *instance > 4_194_302 {
        return None;
    }
    let property = if *kind == 8 {
        "object-name"
    } else {
        "present-value"
    };
    Some(format!("{kind}:{instance}/{property}"))
}
