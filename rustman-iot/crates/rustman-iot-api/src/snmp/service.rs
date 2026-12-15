//! Credential-free agent definitions and explicit runtime admission.
use super::validate_oid_text;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fmt,
    net::{Ipv4Addr, SocketAddr},
};

pub const MAX_AGENT_POINTS: usize = 512;
pub const MAX_AGENT_BYTES: usize = 256 * 1024;
pub const MAX_AGENT_VALUE_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum SnmpAgentValue {
    Integer(i32),
    OctetString(Vec<u8>),
    ObjectIdentifier(String),
    IpAddress(Ipv4Addr),
    Counter32(u32),
    Gauge32(u32),
    TimeTicks(u32),
    Counter64(u64),
}

impl SnmpAgentValue {
    /// # Errors
    /// Rejects oversized bytes and invalid numeric OID text before adapter parsing.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::OctetString(bytes) if bytes.len() > MAX_AGENT_VALUE_BYTES => {
                Err("SNMP agent byte values are limited to 1024 bytes".into())
            }
            Self::ObjectIdentifier(oid) => validate_oid_text(oid),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpAgentPoint {
    pub oid: String,
    pub name: String,
    pub value: SnmpAgentValue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpAgentDefinition {
    pub bind: SocketAddr,
    pub subtree: String,
    pub points: Vec<SnmpAgentPoint>,
}

impl SnmpAgentDefinition {
    /// Checks saved-definition budgets, not authority to start a network listener.
    ///
    /// # Errors
    /// Rejects invalid addresses, duplicate OIDs, names and oversized tables.
    /// Semantic OID parsing and subtree containment are owned by the adapter.
    pub fn validate(&self) -> Result<(), String> {
        if self.bind.ip().is_multicast() || self.bind.ip() == Ipv4Addr::BROADCAST {
            return Err("SNMP agent bind must be a local unicast or wildcard address".into());
        }
        validate_oid_text(&self.subtree)?;
        if self.points.len() > MAX_AGENT_POINTS {
            return Err("SNMP agent tables are limited to 512 points".into());
        }
        let mut seen = BTreeSet::new();
        for point in &self.points {
            validate_oid_text(&point.oid)?;
            if !seen.insert(&point.oid) {
                return Err("SNMP agent OIDs must be unique".into());
            }
            if point.name.len() > 128 || point.name.chars().any(char::is_control) {
                return Err(
                    "SNMP point names allow at most 128 bytes without control characters".into(),
                );
            }
            point.value.validate()?;
        }
        if serde_json::to_vec(self)
            .map_err(|_| "Invalid SNMP agent definition")?
            .len()
            > MAX_AGENT_BYTES
        {
            return Err("SNMP agent definition exceeds 256 KiB".into());
        }
        Ok(())
    }
}

/// Runtime-only start material; persist `definition`, never this command.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpAgentStart {
    pub definition: SnmpAgentDefinition,
    pub community: String,
    pub allow_network: bool,
}

impl fmt::Debug for SnmpAgentStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SnmpAgentStart")
            .field("bind", &self.definition.bind)
            .field("point_count", &self.definition.points.len())
            .field("community", &"[redacted]")
            .field("allow_network", &self.allow_network)
            .finish()
    }
}

impl SnmpAgentStart {
    /// # Errors
    /// Rejects missing credentials and unacknowledged non-loopback exposure.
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
