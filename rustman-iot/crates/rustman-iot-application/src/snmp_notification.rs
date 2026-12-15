//! Credential-free notification authoring; transport and live observations stay separate.
use crate::snmp_value::{default_value, parse_value, value_kind};
use rustman_iot_api::snmp::{
    notification::{SnmpNotificationBinding, SnmpNotificationKind, SnmpNotificationSend},
    service::SnmpAgentValue,
    SnmpConnection,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationDraft {
    pub host: String,
    pub port: u16,
    pub timeout_ms: u64,
    pub kind: SnmpNotificationKind,
    pub trap_oid: String,
    pub uptime_ticks: u32,
    pub bindings: Vec<SnmpNotificationBinding>,
}
impl Default for NotificationDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 162,
            timeout_ms: 3000,
            kind: SnmpNotificationKind::Trap,
            trap_oid: "1.3.6.1.6.3.1.1.5.1".into(),
            uptime_ticks: 0,
            bindings: Vec::new(),
        }
    }
}
impl NotificationDraft {
    /// # Errors
    /// Rejects invalid definitions, runtime credentials and oversized send commands.
    pub fn prepare(&self, community: String) -> Result<SnmpNotificationSend, String> {
        let send = SnmpNotificationSend {
            target: SnmpConnection {
                host: self.host.clone(),
                port: self.port,
                timeout_ms: self.timeout_ms,
                community,
            },
            kind: self.kind,
            trap_oid: self.trap_oid.clone(),
            uptime_ticks: self.uptime_ticks,
            bindings: self.bindings.clone(),
        };
        send.validate()?;
        Ok(send)
    }
    /// # Errors
    /// Rejects invalid credential-free authoring fields and payload budgets.
    pub fn validate(&self) -> Result<(), String> {
        // Validate non-secret authoring independently; actual credentials are checked at Send.
        self.prepare("validation".into()).map(|_| ())
    }
    /// # Errors
    /// Rejects full or invalid drafts without partially adding a binding.
    pub fn add(&self) -> Result<Self, String> {
        let mut next = self.clone();
        let index = (1..=17)
            .find(|i| {
                !next
                    .bindings
                    .iter()
                    .any(|b| b.oid == format!("1.3.6.1.4.1.{i}.0"))
            })
            .ok_or("Notification binding address budget exhausted")?;
        next.bindings.push(SnmpNotificationBinding {
            oid: format!("1.3.6.1.4.1.{index}.0"),
            value: SnmpAgentValue::Counter64(0),
        });
        next.validate()?;
        Ok(next)
    }
    /// # Errors
    /// Rejects stale rows, invalid types, values and notification size limits.
    pub fn edit(&self, row: usize, field: &str, text: &str) -> Result<Self, String> {
        let mut next = self.clone();
        let binding = next
            .bindings
            .get_mut(row)
            .ok_or("Binding changed; reopen the cell")?;
        match field {
            "oid" => binding.oid = text.trim().into(),
            "value" => binding.value = parse_value(value_kind(&binding.value), text)?,
            "kind" if text != value_kind(&binding.value) => {
                binding.value = default_value(text)?;
            }
            "kind" => {}
            _ => return Err("Unknown notification field".into()),
        }
        next.validate()?;
        Ok(next)
    }
}
