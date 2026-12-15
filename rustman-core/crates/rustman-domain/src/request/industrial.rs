//! Immutable industrial scenario input. Transport and point decoding belong to IoT adapters.
use serde::{Deserialize, Serialize};
pub const MODBUS_POINT_TYPES: &[&str] = &["bool", "uint16", "int16", "uint32", "int32", "uint64", "int64", "float32", "float64"];
pub const PLC_POINT_TYPES: &[&str] = &["bool", "uint16", "int16", "uint32", "int32", "float32", "dint", "real"];
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModbusTransport {
    #[default]
    Tcp,
    Rtu,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndustrialDefinition {
    #[serde(default)]
    pub transport: ModbusTransport,
    #[serde(default)]
    pub serial: rustman_serial::SerialConfig,
    pub host: String,
    pub port: u16,
    pub timeout_ms: u64,
    pub point: IndustrialPoint,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndustrialPoint {
    pub target: String,
    pub count: u32,
    pub data_type: String,
    pub unit: u8,
    pub address_base: u8,
    pub byte_swap: bool,
    pub word_order: String,
    pub scale: String,
    pub offset: String,
}
impl Default for IndustrialDefinition {
    fn default() -> Self {
        Self {
            transport: ModbusTransport::Tcp,
            serial: Default::default(),
            host: "127.0.0.1".into(),
            port: 502,
            timeout_ms: 3000,
            point: IndustrialPoint {
                target: "holding:0".into(),
                count: 1,
                data_type: "uint16".into(),
                unit: 1,
                address_base: 0,
                byte_swap: false,
                word_order: "big".into(),
                scale: "1".into(),
                offset: "0".into(),
            },
        }
    }
}
impl IndustrialDefinition {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.transport == ModbusTransport::Rtu {
            self.serial.validate().map_err(|_| "Invalid RTU serial framing or device")?;
            if self.serial.data_bits != 8 || self.serial.flow_control != rustman_serial::FlowControl::None
                || self.point.unit > 247 || self.timeout_ms > 120000 {
                return Err("RTU requires 8 data bits, no flow control, unit 1-247 and timeout at most 120000 ms");
            }
        }
        if (self.transport == ModbusTransport::Tcp && (self.host.trim().is_empty()
            || self.host.len() > 253
            || self.host.chars().any(char::is_control)
            || self.port == 0))
            || !(100..=300000).contains(&self.timeout_ms)
            || !(1..=2000).contains(&self.point.count)
            || self.point.unit == 0
            || self.point.address_base > 1
            || !MODBUS_POINT_TYPES.contains(&self.point.data_type.as_str())
            || !matches!(self.point.word_order.as_str(), "big" | "little")
            || [
                &self.point.target,
                &self.point.data_type,
                &self.point.word_order,
                &self.point.scale,
                &self.point.offset,
            ]
            .iter()
            .any(|v| v.is_empty() || v.len() > 1024)
        {
            return Err("Invalid bounded Modbus read definition");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum IndustrialInput {
    Modbus(IndustrialDefinition),
    OpcUa(OpcUaDefinition),
    Plc(PlcReadDefinition),
}
impl IndustrialInput {
    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Modbus(v) => v.validate(),
            Self::OpcUa(v) => v.validate(),
            Self::Plc(v) => v.validate(),
        }
    }
    pub fn host(&self) -> &str {
        match self {
            Self::Modbus(v) => if v.transport == ModbusTransport::Rtu { &v.serial.device } else { &v.host },
            Self::OpcUa(v) => &v.host,
            Self::Plc(v) => &v.host,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlcProtocol {
    SiemensS7,
    OmronFins,
    MitsubishiMc,
    EthernetIp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlcReadDefinition {
    pub protocol: PlcProtocol,
    pub host: String,
    pub port: u16,
    pub timeout_ms: u64,
    pub target: String,
    pub data_type: String,
    pub word_order: String,
    pub byte_swap: bool,
    pub options: std::collections::BTreeMap<String, String>,
}
impl Default for PlcReadDefinition {
    fn default() -> Self {
        Self {
            protocol: PlcProtocol::MitsubishiMc,
            host: "127.0.0.1".into(),
            port: 1025,
            timeout_ms: 3000,
            target: "D100".into(),
            data_type: "uint16".into(),
            word_order: "big".into(),
            byte_swap: false,
            options: Default::default(),
        }
    }
}
impl PlcReadDefinition {
    pub fn validate(&self) -> Result<(), &'static str> {
        let allowed: &[&str] = match self.protocol {
            PlcProtocol::SiemensS7 => &["rack", "slot", "connection_type"],
            PlcProtocol::OmronFins => &["source_node", "destination_node", "unit"],
            PlcProtocol::MitsubishiMc => &[
                "network",
                "station",
                "module_io",
                "multidrop",
                "plc_profile",
                "frame",
                "monitoring_timer",
            ],
            PlcProtocol::EthernetIp => &[],
        };
        if self.host.trim().is_empty()
            || self.host.len() > 253
            || self.host.chars().any(char::is_control)
            || self.port == 0
            || !(100..=300000).contains(&self.timeout_ms)
            || self.target.trim().is_empty()
            || self.target.len() > 512
            || !PLC_POINT_TYPES.contains(&self.data_type.as_str())
            || !matches!(self.word_order.as_str(), "big" | "little")
            || self.options.len() > 8
            || self.options.iter().any(|(k, v)| {
                !allowed.contains(&k.as_str())
                    || v.is_empty()
                    || v.len() > 64
                    || v.chars().any(char::is_control)
            })
        {
            return Err("Invalid bounded PLC scalar read configuration or unsupported option");
        }
        Ok(())
    }
}
/// Independently qualified anonymous channel security; no implicit trust or downgrade.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpcUaSecurity {
    pub mode: OpcUaSecurityMode,
    pub pki_dir: String,
    pub certificate_path: String,
    pub private_key_path: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpcUaSecurityMode {
    #[default]
    None,
    Basic256Sha256SignAndEncrypt,
}
impl OpcUaSecurity {
    pub fn validate(&self) -> Result<(), &'static str> {
        let paths = [&self.pki_dir, &self.certificate_path, &self.private_key_path];
        if self.mode == OpcUaSecurityMode::None {
            if paths.iter().any(|p| !p.is_empty()) {
                return Err("Clear identity paths when selecting unencrypted OPC UA");
            }
        } else if paths.iter().any(|p| p.len() > 4096 || p.chars().any(char::is_control)
            || !(std::path::Path::new(p).is_absolute() || (p.starts_with("{{") && p.ends_with("}}")))) {
            return Err("Secure OPC UA requires absolute identity/PKI paths or explicit runtime bindings");
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpcUaDefinition {
    #[serde(default)]
    pub security: OpcUaSecurity,
    pub host: String,
    pub port: u16,
    pub endpoint_path: String,
    pub timeout_ms: u64,
    pub nodes: Vec<String>,
    pub publishing_ms: u64,
}
impl Default for OpcUaDefinition {
    fn default() -> Self {
        Self {
            security: Default::default(),
            host: "127.0.0.1".into(),
            port: 4840,
            endpoint_path: "/".into(),
            timeout_ms: 5000,
            nodes: vec!["ns=2;s=counter".into()],
            publishing_ms: 250,
        }
    }
}
impl OpcUaDefinition {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.security.validate()?;
        if self.host.trim().is_empty()
            || self.host.len() > 253
            || self.host.chars().any(char::is_control)
            || self.port == 0
            || !(100..=300000).contains(&self.timeout_ms)
            || !(100..=60000).contains(&self.publishing_ms)
            || self.endpoint_path.len() > 1024
            || self.nodes.is_empty()
            || self.nodes.len() > 64
            || self
                .nodes
                .iter()
                .any(|n| n.trim().is_empty() || n.len() > 512)
            || self
                .nodes
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != self.nodes.len()
        {
            return Err("Invalid bounded OPC UA read configuration");
        }
        Ok(())
    }
}
