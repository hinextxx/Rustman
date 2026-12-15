//! Non-secret editor drafts. Runtime connection validation remains in adapters/application.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IndustrialConnectionsDraft {
    pub opcua: OpcUaConnectionDraft,
    pub ethernet_ip: EthernetIpConnectionDraft,
    pub bacnet: BacnetConnectionDraft,
    pub s7: S7ConnectionDraft,
    pub fins: FinsConnectionDraft,
    pub mc: McConnectionDraft,
}

impl IndustrialConnectionsDraft {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpcUaConnectionDraft {
    pub host: String,
    pub port: String,
    pub path: String,
    pub timeout_ms: String,
}
impl Default for OpcUaConnectionDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: "4840".into(),
            path: "/".into(),
            timeout_ms: "3000".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EthernetIpConnectionDraft {
    pub host: String,
    pub port: String,
    pub timeout_ms: String,
}
impl Default for EthernetIpConnectionDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: "44818".into(),
            timeout_ms: "3000".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BacnetConnectionDraft {
    pub host: String,
    pub port: String,
    pub timeout_ms: String,
}
impl Default for BacnetConnectionDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: "47808".into(),
            timeout_ms: "3000".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S7ConnectionDraft {
    pub host: String,
    pub port: String,
    pub rack: String,
    pub slot: String,
    pub connection_type: String,
    pub timeout_ms: String,
}
impl Default for S7ConnectionDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: "102".into(),
            rack: "0".into(),
            slot: "2".into(),
            connection_type: "PG".into(),
            timeout_ms: "3000".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinsConnectionDraft {
    pub host: String,
    pub port: String,
    pub source_node: String,
    pub destination_node: String,
    pub unit: String,
    pub word_order: String,
    pub timeout_ms: String,
}
impl Default for FinsConnectionDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: "9600".into(),
            source_node: "11".into(),
            destination_node: "1".into(),
            unit: "0".into(),
            word_order: "CDAB".into(),
            timeout_ms: "3000".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McConnectionDraft {
    pub host: String,
    pub port: String,
    pub profile: String,
    pub network: String,
    pub station: String,
    pub module_io: String,
    pub multidrop: String,
    pub timeout_ms: String,
}
impl Default for McConnectionDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: "1025".into(),
            profile: "QnU built-in \u{b7} Binary 3E".into(),
            network: "0".into(),
            station: "255".into(),
            module_io: "0x03FF".into(),
            multidrop: "0".into(),
            timeout_ms: "3000".into(),
        }
    }
}
