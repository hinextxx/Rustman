//! Bounded write admission and ordered outcomes; no transport or automatic retries.
use crate::{Point, definitions::parse_value, preview_engineering_write};
use rustman_iot_api::{DataValue, OperationKind, OperationRequest, ProtocolId};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_BATCH_WRITES: usize = 16;
pub const OPCUA_SCALAR_TYPES: &[&str] = &[
    "bool", "byte", "int16", "uint16", "int32", "uint32", "int64", "uint64", "float", "double",
    "string",
];

#[derive(Clone, Debug)]
pub enum Target {
    Modbus(Point),
    PlcWord(Point),
    OpcUa { node: String, data_type: String },
}

pub fn supports_point_batch(protocol: &ProtocolId) -> bool {
    crate::is_modbus(protocol) || matches!(protocol, ProtocolId::OmronFins | ProtocolId::MitsubishiMc)
}
#[derive(Clone, Debug)]
pub struct WriteItem {
    pub label: String,
    request: OperationRequest,
}
#[derive(Clone, Debug)]
pub struct WritePlan {
    protocol: ProtocolId,
    items: Vec<WriteItem>,
}
impl WritePlan {
    /// # Errors
    /// Rejects unsupported types/protocols, duplicates, overlapping ranges, disabled
    /// points, invalid values and batches above 16 items before any device operation.
    pub fn prepare(protocol: ProtocolId, values: Vec<(Target, String)>) -> Result<Self, String> {
        if values.is_empty() || values.len() > MAX_BATCH_WRITES {
            return Err("Select 1..16 points for one sequential write batch".into());
        }
        let mut keys = BTreeSet::new();
        let mut items = Vec::new();
        for (target, text) in values {
            if text.len() > 1024 {
                return Err("Each batch value is limited to 1024 bytes".into());
            }
            let (label, request) = match target {
                Target::Modbus(point)
                    if matches!(protocol, ProtocolId::ModbusTcp | ProtocolId::ModbusRtu) =>
                {
                    if !point.enabled {
                        return Err("Disabled points cannot be batch-written".into());
                    }
                    let preview = preview_engineering_write(&point, &protocol, &text, false)?;
                    let range = point.modbus_range()?;
                    for address in u32::from(range.address)
                        ..u32::from(range.address) + range.quantity
                    {
                        if !keys.insert(format!("{}:{}:{address}", point.unit, range.area)) {
                            return Err("Batch targets must not overlap".into());
                        }
                    }
                    (
                        format!("{} | {}", point.name, preview.description),
                        preview.write,
                    )
                }
                Target::PlcWord(point) if matches!(protocol, ProtocolId::OmronFins | ProtocolId::MitsubishiMc) => {
                    if !point.enabled || point.count != 1 || point.scale != "1" || point.offset != "0"
                        || point.byte_swap || point.word_order != "big" || point.address_base != 0
                    { return Err("FINS/MC batches require enabled, unscaled single words with base 0, big word order and no byte swap".into()); }
                    // Deliberately admit a narrow canonical subset, not another address parser.
                    let address = point.target.strip_prefix('D').and_then(|s| s.parse::<u16>().ok())
                        .filter(|n| point.target == format!("D{n}"))
                        .ok_or("FINS/MC batch targets are canonical D0..D65535 only; aliases and other areas require individual writes")?;
                    if !keys.insert(format!("D{address}")) { return Err("Batch targets must not overlap".into()); }
                    let value = match point.data_type.as_str() {
                        "uint16" => text.trim().parse::<u16>().map(|v| DataValue::Unsigned(u64::from(v))).map_err(|_| "Enter an unsigned 16-bit value")?,
                        "int16" => text.trim().parse::<i16>().map(|v| DataValue::Signed(i64::from(v))).map_err(|_| "Enter a signed 16-bit value")?,
                        _ => return Err("FINS/MC batches qualify uint16 and int16 D words only; use individual writes for other types".into()),
                    };
                    let mut request = point.read_request(&protocol)?;
                    request.operation = OperationKind::Write;
                    request.value = Some(value);
                    (format!("{} | {} | {} = {}", point.name, point.target, point.data_type, text.trim()), request)
                }
                Target::OpcUa { node, data_type } if protocol == ProtocolId::OpcUa => {
                    if node.trim().is_empty() || node.len() > 512 || !keys.insert(node.clone()) {
                        return Err(
                            "OPC UA targets must be nonempty, unique and at most 512 bytes".into(),
                        );
                    }
                    if !OPCUA_SCALAR_TYPES.contains(&data_type.as_str()) {
                        return Err("Choose a supported OPC UA scalar type".into());
                    }
                    let value = if data_type == "string" {
                        DataValue::Text(text.clone())
                    } else {
                        parse_value(&data_type, &text)?
                    };
                    validate_scalar(&data_type, &value)?;
                    (
                        format!("{node} | {data_type} = {text}"),
                        OperationRequest {
                            operation: OperationKind::Write,
                            target: node,
                            quantity: Some(1),
                            value: Some(value),
                            options: BTreeMap::from([(
                                "data_type".into(),
                                DataValue::Text(data_type),
                            )]),
                        },
                    )
                }
                _ => {
                    return Err(
                        "Batch writes support Modbus, qualified FINS/MC D words and OPC UA scalars only".into(),
                    );
                }
            };
            items.push(WriteItem { label, request });
        }
        Ok(Self { protocol, items })
    }
    pub fn protocol(&self) -> &ProtocolId {
        &self.protocol
    }
    pub fn items(&self) -> &[WriteItem] {
        &self.items
    }
}

fn validate_scalar(kind: &str, value: &DataValue) -> Result<(), String> {
    let valid = match (kind, value) {
        ("byte", DataValue::Unsigned(v)) => u8::try_from(*v).is_ok(),
        ("uint16", DataValue::Unsigned(v)) => u16::try_from(*v).is_ok(),
        ("uint32", DataValue::Unsigned(v)) => u32::try_from(*v).is_ok(),
        ("int16", DataValue::Signed(v)) => i16::try_from(*v).is_ok(),
        ("int32", DataValue::Signed(v)) => i32::try_from(*v).is_ok(),
        ("float", DataValue::Float(v)) => v.abs() <= f64::from(f32::MAX),
        _ => true,
    };
    if valid {
        Ok(())
    } else {
        Err(format!("Value exceeds {kind}"))
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub enum Outcome {
    NotSent,
    InFlight,
    Acknowledged,
    Uncertain(String),
}
#[derive(Clone, Debug, Serialize)]
pub struct WriteReport {
    pub labels: Vec<String>,
    pub outcomes: Vec<Outcome>,
    pub reason: String,
    pub finished: bool,
}
pub struct WriteSequence {
    plan: WritePlan,
    next: usize,
    pending: Option<usize>,
    report: WriteReport,
}
impl WriteSequence {
    pub fn new(plan: WritePlan) -> Self {
        let report = WriteReport {
            labels: plan.items.iter().map(|i| i.label.clone()).collect(),
            outcomes: vec![Outcome::NotSent; plan.items.len()],
            reason: "Ready".into(),
            finished: false,
        };
        Self {
            plan,
            next: 0,
            pending: None,
            report,
        }
    }
    /// Call only between drained exchanges. A canceled in-flight write is not undone.
    pub fn next_request(&mut self, canceled: bool) -> Option<OperationRequest> {
        if self.pending.is_some() || self.report.finished {
            return None;
        }
        if canceled || self.next == self.plan.items.len() {
            self.report.finished = true;
            self.report.reason = if canceled {
                "Stopped; remaining points were not sent"
            } else {
                "Finished; acknowledgments only, no read-back or actuation verification"
            }
            .into();
            return None;
        }
        let index = self.next;
        self.next += 1;
        self.pending = Some(index);
        self.report.outcomes[index] = Outcome::InFlight;
        self.report.reason = format!("Writing {} of {}", index + 1, self.plan.items.len());
        Some(self.plan.items[index].request.clone())
    }
    pub fn complete(&mut self, result: Result<(), String>) {
        let Some(index) = self.pending.take() else {
            return;
        };
        self.report.outcomes[index] = match result {
            Ok(()) => Outcome::Acknowledged,
            Err(error) => {
                self.report.finished = true;
                self.report.reason =
                    "Stopped on first failure; no rollback, retry or remaining writes".into();
                Outcome::Uncertain(error.chars().take(1024).collect())
            }
        };
    }
    pub fn report(&self) -> WriteReport {
        self.report.clone()
    }
}
