//! Notification definitions and observations; no implicit listener or credential persistence.
use super::{service::SnmpAgentValue, validate_oid_text, SnmpBinding, SnmpConnection};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};

pub const MAX_NOTIFICATION_BINDINGS: usize = 16;
pub const MAX_NOTIFICATION_BYTES: usize = 64 * 1024;
pub const MAX_NOTIFICATION_ROWS: usize = 128;
pub const MAX_NOTIFICATION_HISTORY_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpReceiverDefinition {
    pub bind: SocketAddr,
    pub allowed_sources: Vec<IpAddr>,
}
impl SnmpReceiverDefinition {
    /// # Errors
    /// Rejects multicast/broadcast listeners and missing or unbounded source allowlists.
    pub fn validate(&self) -> Result<(), String> {
        if self.bind.ip().is_multicast() || self.bind.ip() == Ipv4Addr::BROADCAST {
            return Err("SNMP receiver requires a local unicast or wildcard bind".into());
        }
        if self.allowed_sources.is_empty()
            || self.allowed_sources.len() > 16
            || self
                .allowed_sources
                .iter()
                .any(|ip| ip.is_unspecified() || ip.is_multicast() || *ip == Ipv4Addr::BROADCAST)
        {
            return Err("SNMP receiver requires 1..16 explicit unicast source IPs; these are not authenticated identities".into());
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpReceiverStart {
    pub definition: SnmpReceiverDefinition,
    pub community: String,
    pub allow_network: bool,
}
impl fmt::Debug for SnmpReceiverStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SnmpReceiverStart")
            .field("definition", &self.definition)
            .field("community", &"[redacted]")
            .field("allow_network", &self.allow_network)
            .finish()
    }
}
impl SnmpReceiverStart {
    /// # Errors
    /// Rejects missing communities and unacknowledged plaintext network exposure.
    pub fn validate(&self) -> Result<(), String> {
        self.definition.validate()?;
        if self.community.is_empty() || self.community.len() > 255 {
            return Err(
                "SNMP v2c community must contain 1..255 bytes; it is sent in plaintext".into(),
            );
        }
        if !self.definition.bind.ip().is_loopback() && !self.allow_network {
            return Err("SNMP plaintext network exposure requires explicit acknowledgement".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnmpNotificationKind {
    Trap,
    Inform,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpNotificationBinding {
    pub oid: String,
    pub value: SnmpAgentValue,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpNotificationSend {
    pub target: SnmpConnection,
    pub kind: SnmpNotificationKind,
    pub trap_oid: String,
    pub uptime_ticks: u32,
    pub bindings: Vec<SnmpNotificationBinding>,
}
impl fmt::Debug for SnmpNotificationSend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SnmpNotificationSend")
            .field("target", &self.target)
            .field("kind", &self.kind)
            .field("binding_count", &self.bindings.len())
            .finish_non_exhaustive()
    }
}
impl SnmpNotificationSend {
    /// # Errors
    /// Rejects oversized explicit sends before transport preparation; no retries are implied.
    pub fn validate(&self) -> Result<(), String> {
        self.target.validate()?;
        validate_oid_text(&self.trap_oid)?;
        if self.bindings.len() > MAX_NOTIFICATION_BINDINGS {
            return Err("SNMP notifications allow at most 16 additional bindings".into());
        }
        for binding in &self.bindings {
            validate_oid_text(&binding.oid)?;
            binding.value.validate()?;
        }
        if serde_json::to_vec(self)
            .map_err(|_| "Invalid SNMP notification")?
            .len()
            > 4096
        {
            return Err("SNMP send definition exceeds 4 KiB".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnmpSendOutcome {
    DatagramSent,
    ReceiverAcknowledged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnmpLocalAck {
    NotApplicable,
    Sent,
    SuppressedBySize,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpNotificationEvent {
    pub sequence: u64,
    pub kind: SnmpNotificationKind,
    pub source: SocketAddr,
    pub received_unix_ms: u64,
    pub trap_oid: String,
    pub uptime_ticks: u32,
    pub bindings: Vec<SnmpBinding>,
    pub local_ack: SnmpLocalAck,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpNotificationSnapshot {
    pub events: Vec<SnmpNotificationEvent>,
    pub last_sequence: u64,
    pub evicted: u64,
    pub policy_rejected: u64,
    pub running: bool,
    pub error: Option<String>,
}
