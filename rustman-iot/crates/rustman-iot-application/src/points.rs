use std::collections::{BTreeMap, BTreeSet};

use rustman_iot_api::{DataValue, OperationKind, OperationRequest, ProtocolId};
use serde::{Deserialize, Serialize};

pub const MAX_POINT_LISTS: usize = 16;
pub const MAX_POINTS: usize = 128;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PointList {
    pub id: String,
    pub name: String,
    pub protocol: ProtocolId,
    pub interval_ms: u64,
    pub points: Vec<Point>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub target: String,
    pub count: u32,
    pub data_type: String,
    pub unit: u8,
    /// Zero-based wire offset or one-based offset, not 4xxxx reference notation.
    pub address_base: u8,
    pub byte_swap: bool,
    pub word_order: String,
    pub scale: String,
    pub offset: String,
}

impl Default for Point {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "Point".into(),
            enabled: true,
            target: "holding:0".into(),
            count: 1,
            data_type: "uint16".into(),
            unit: 1,
            address_base: 0,
            byte_swap: false,
            word_order: "big".into(),
            scale: "1".into(),
            offset: "0".into(),
        }
    }
}

pub fn supports_point_lists(protocol: &ProtocolId) -> bool {
    matches!(protocol, ProtocolId::ModbusTcp | ProtocolId::ModbusRtu
        | ProtocolId::SiemensS7 | ProtocolId::EthernetIp
        | ProtocolId::OmronFins | ProtocolId::MitsubishiMc)
}

pub fn is_modbus(protocol: &ProtocolId) -> bool {
    matches!(protocol, ProtocolId::ModbusTcp | ProtocolId::ModbusRtu)
}

/// Validates persisted definitions without requiring valid device addresses.
///
/// # Errors
/// Rejects oversized documents, duplicate identities and invalid scheduling parameters.
pub fn validate_point_lists(lists: &[PointList]) -> Result<(), String> {
    if lists.len() > MAX_POINT_LISTS {
        return Err("At most 16 point lists are supported".into());
    }
    let mut ids = BTreeSet::new();
    for list in lists {
        if list.id.is_empty()
            || list.id.len() > 128
            || !ids.insert(&list.id)
            || list.name.trim().is_empty()
            || list.name.len() > 128
            || !supports_point_lists(&list.protocol)
            || !(100..=60_000).contains(&list.interval_ms)
            || list.points.len() > MAX_POINTS
        {
            return Err("Invalid point list identity, protocol, interval or capacity".into());
        }
        let mut points = BTreeSet::new();
        for point in &list.points {
            if point.id.is_empty()
                || point.id.len() > 128
                || !points.insert(&point.id)
                || point.name.trim().is_empty()
                || point.name.len() > 128
                || point.target.len() > 1024
                || point.data_type.len() > 32
                || point.word_order.len() > 16
                || point.scale.len() > 32
                || point.offset.len() > 32
            {
                return Err("Invalid point identity or oversized point definition".into());
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModbusRange {
    pub area: String,
    pub address: u16,
    pub quantity: u32,
    pub limit: u32,
}

impl Point {
    /// Builds a read-only operation using an existing adapter's options.
    ///
    /// # Errors
    /// Returns an actionable local validation error before network traffic.
    pub fn read_request(&self, protocol: &ProtocolId) -> Result<OperationRequest, String> {
        if self.target.trim().is_empty() || self.count == 0 || self.count > 2000 {
            return Err("Target is required; count must be 1..2000".into());
        }
        let mut options = BTreeMap::new();
        let (target, quantity) = if is_modbus(protocol) {
            if *protocol == ProtocolId::ModbusRtu && !(1..=247).contains(&self.unit) {
                return Err("RTU point unit must be 1..247; broadcasts are not read".into());
            }
            let range = self.modbus_range()?;
            options.insert("unit_id".into(), DataValue::Unsigned(u64::from(self.unit)));
            (format!("{}:{}", range.area, range.address), range.quantity)
        } else {
            if !supports_point_lists(protocol) {
                return Err("Protocol does not support point lists".into());
            }
            if *protocol == ProtocolId::EthernetIp && self.count != 1 {
                return Err(
                    "EtherNet/IP reads one tag per point; use an array tag for arrays".into(),
                );
            }
            options.insert("data_type".into(), DataValue::Text(self.data_type.clone()));
            if *protocol == ProtocolId::OmronFins {
                options.insert(
                    "word_order".into(),
                    DataValue::Text(
                        match (self.word_order.as_str(), self.byte_swap) {
                            ("big", false) => "ABCD",
                            ("big", true) => "BADC",
                            ("little", false) => "CDAB",
                            _ => "DCBA",
                        }
                        .into(),
                    ),
                );
            }
            (self.target.clone(), self.count)
        };
        Ok(OperationRequest {
            operation: OperationKind::Read,
            target,
            quantity: Some(quantity),
            value: None,
            options,
        })
    }

    /// Resolves explicit address convention and checks register/bit limits.
    ///
    /// # Errors
    /// Rejects unsupported types, invalid ranges, invalid scaling and ambiguous conventions.
    pub fn modbus_range(&self) -> Result<ModbusRange, String> {
        let (area, address) = self
            .target
            .split_once(':')
            .ok_or("Use area:offset, e.g. holding:0")?;
        let bits = matches!(area, "coil" | "discrete");
        if !bits && !matches!(area, "holding" | "input") {
            return Err("Area must be holding, input, coil or discrete".into());
        }
        if self.address_base > 1 {
            return Err("Address base must be 0 or 1".into());
        }
        let address = address
            .parse::<u32>()
            .map_err(|_| "Invalid address")?
            .checked_sub(u32::from(self.address_base))
            .ok_or("Address precedes its base")?;
        let width = if bits {
            if self.data_type != "bool" {
                return Err("Bit areas require bool display type".into());
            }
            1
        } else {
            register_width(&self.data_type)?
        };
        let quantity = self.count.checked_mul(width).ok_or("Read count overflow")?;
        let limit = if bits { 2000 } else { 125 };
        if quantity == 0
            || quantity > limit
            || address.checked_add(quantity).is_none_or(|end| end > 65_536)
        {
            return Err(format!(
                "Read exceeds address space or {limit}-element limit"
            ));
        }
        if !matches!(self.word_order.as_str(), "big" | "little") {
            return Err("Word order must be big or little".into());
        }
        self.scaling()?;
        Ok(ModbusRange {
            area: area.into(),
            address: u16::try_from(address).map_err(|_| "Address overflow")?,
            quantity,
            limit,
        })
    }

    fn scaling(&self) -> Result<(f64, f64), String> {
        let scale = self.scale.parse::<f64>().map_err(|_| "Invalid scale")?;
        let offset = self.offset.parse::<f64>().map_err(|_| "Invalid offset")?;
        if !scale.is_finite() || !offset.is_finite() {
            return Err("Scale and offset must be finite".into());
        }
        Ok((scale, offset))
    }

    /// Decodes a Modbus slice; the caller retains the unmodified raw sample.
    ///
    /// # Errors
    /// Rejects truncated or incorrectly typed register data and non-finite scaled output.
    pub fn decode(&self, protocol: &ProtocolId, raw: &DataValue) -> Result<DataValue, String> {
        if !is_modbus(protocol) {
            return Ok(raw.clone());
        }
        let range = self.modbus_range()?;
        let DataValue::List(values) = raw else {
            return Err("Expected raw Modbus list".into());
        };
        if values.len() != range.quantity as usize {
            return Err("Truncated Modbus response".into());
        }
        if matches!(range.area.as_str(), "coil" | "discrete") {
            if values.iter().any(|v| !matches!(v, DataValue::Boolean(_))) {
                return Err("Expected bit values".into());
            }
            return Ok(raw.clone());
        }
        let width = register_width(&self.data_type)? as usize;
        let mut decoded = Vec::new();
        let (scale, offset) = self.scaling()?;
        for chunk in values.chunks_exact(width) {
            let mut words = chunk
                .iter()
                .map(|v| match v {
                    DataValue::Unsigned(v) => {
                        u16::try_from(*v).map_err(|_| "Register exceeds uint16")
                    }
                    _ => Err("Expected uint16 register"),
                })
                .collect::<Result<Vec<_>, _>>()?;
            if self.word_order == "little" {
                words.reverse();
            }
            let bytes: Vec<u8> = words
                .into_iter()
                .flat_map(|w| {
                    if self.byte_swap {
                        w.to_le_bytes()
                    } else {
                        w.to_be_bytes()
                    }
                })
                .collect();
            let value = decode_bytes(&self.data_type, &bytes)?;
            decoded.push(if self.scale == "1" && self.offset == "0" {
                value
            } else {
                #[allow(clippy::cast_precision_loss)]
                let numeric = match value {
                    DataValue::Unsigned(v) => v as f64,
                    DataValue::Signed(v) => v as f64,
                    DataValue::Float(v) => v,
                    _ => return Err("Scaling requires numeric values".into()),
                };
                let scaled = numeric * scale + offset;
                if !scaled.is_finite() {
                    return Err("Non-finite scaled value".into());
                }
                DataValue::Float(scaled)
            });
        }
        Ok(DataValue::List(decoded))
    }
}

fn register_width(kind: &str) -> Result<u32, String> {
    match kind {
        "uint16" | "int16" => Ok(1),
        "uint32" | "int32" | "float32" => Ok(2),
        "uint64" | "int64" | "float64" => Ok(4),
        _ => Err("Register type must be uint/int 16/32/64 or float32/64".into()),
    }
}

fn decode_bytes(kind: &str, bytes: &[u8]) -> Result<DataValue, String> {
    macro_rules! decode {
        ($t:ty) => {
            <$t>::from_be_bytes(bytes.try_into().map_err(|_| "Invalid value width")?)
        };
    }
    Ok(match kind {
        "uint16" => DataValue::Unsigned(u64::from(decode!(u16))),
        "int16" => DataValue::Signed(i64::from(decode!(i16))),
        "uint32" => DataValue::Unsigned(u64::from(decode!(u32))),
        "int32" => DataValue::Signed(i64::from(decode!(i32))),
        "uint64" => DataValue::Unsigned(decode!(u64)),
        "int64" => DataValue::Signed(decode!(i64)),
        "float32" => DataValue::Float(f64::from(decode!(f32))),
        "float64" => DataValue::Float(decode!(f64)),
        _ => return Err("Unsupported display type".into()),
    })
}
