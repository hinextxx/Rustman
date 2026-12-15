//! Bounded SNMP read definitions and observations; no stack or GUI dependency.
use crate::DataValue;
use serde::{Deserialize, Serialize};
use std::fmt;
mod ipc;
pub mod service;
pub mod notification;

pub const MAX_OIDS: usize = 16;
pub const MAX_ROWS: u16 = 512;
pub const MAX_PAGES: u16 = 64;
pub const MAX_REPLY_BYTES: usize = 256 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpConnection {
    pub host: String,
    pub port: u16,
    pub community: String,
    pub timeout_ms: u64,
}

impl fmt::Debug for SnmpConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SnmpConnection")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("community", &"[redacted]")
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

impl SnmpConnection {
    /// Validates the qualified v2c UDP connection before name resolution.
    ///
    /// # Errors
    /// Rejects empty, oversized or invalid endpoint/deadline/credential fields.
    pub fn validate(&self) -> Result<(), String> {
        if self.host.is_empty()
            || self.host.len() > 253
            || self.host.chars().any(char::is_whitespace)
            || self.host.chars().any(char::is_control)
            || self.port == 0
            || !(100..=30_000).contains(&self.timeout_ms)
        {
            return Err("SNMP needs a host, port 1..65535 and timeout 100..30000 ms".into());
        }
        if self.community.is_empty() || self.community.len() > 255 {
            return Err(
                "SNMP v2c community must contain 1..255 bytes; it is sent in plaintext".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SnmpCommand {
    Get { oids: Vec<String> },
    GetNext { oids: Vec<String> },
    GetBulk { oids: Vec<String>, repetitions: u16 },
    Walk { root: String, rows: u16, pages: u16 },
}

impl SnmpCommand {
    /// Checks application limits; semantic OID parsing remains upstream-owned.
    ///
    /// # Errors
    /// Rejects unbounded pages, counts and oversized/non-numeric OID text.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Get { oids } | Self::GetNext { oids } | Self::GetBulk { oids, .. } => {
                if oids.is_empty() || oids.len() > MAX_OIDS {
                    return Err("Read 1..16 numeric OIDs per operation".into());
                }
                for oid in oids {
                    validate_oid_text(oid)?;
                }
                if let Self::GetBulk { repetitions, .. } = self {
                    if !(1..=16).contains(repetitions) {
                        return Err("GETBULK repetitions must be 1..16".into());
                    }
                }
            }
            Self::Walk { root, rows, pages } => {
                validate_oid_text(root)?;
                if !(1..=MAX_ROWS).contains(rows) || !(1..=MAX_PAGES).contains(pages) {
                    return Err("Walk is limited to 1..512 rows and 1..64 pages".into());
                }
            }
        }
        Ok(())
    }
}

fn validate_oid_text(oid: &str) -> Result<(), String> {
    if oid.is_empty()
        || oid.len() > 1024
        || !oid
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        Err("Use a numeric OID of at most 1024 bytes".into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnmpValueKind {
    Integer,
    OctetString,
    ObjectIdentifier,
    IpAddress,
    Counter32,
    Gauge32,
    UInteger32,
    TimeTicks,
    Opaque,
    Nsap,
    Counter64,
    Null,
    NoSuchObject,
    NoSuchInstance,
    EndOfMibView,
    Unknown { tag: u8 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpBinding {
    pub oid: String,
    pub kind: SnmpValueKind,
    pub value: DataValue,
    pub received_unix_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnmpCompletion {
    Complete,
    RowLimit,
    PageLimit,
    ByteLimit,
    Timeout,
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpReply {
    pub bindings: Vec<SnmpBinding>,
    pub completion: SnmpCompletion,
    pub pages: u16,
    pub message: String,
}
