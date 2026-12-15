use crate::{is_modbus, Point};
use rustman_iot_api::{DataValue, OperationKind, OperationRequest, ProtocolId};

#[derive(Clone, Debug)]
pub struct PointWritePreview {
    pub write: OperationRequest,
    pub read_back: Option<OperationRequest>,
    pub description: String,
}

/// Builds an immutable preview. Values are raw, never implicitly inverse-scaled.
///
/// # Errors
/// Rejects invalid JSON, read-only Modbus areas and mismatched raw element counts.
pub fn preview_point_write(
    point: &Point,
    protocol: &ProtocolId,
    json: &str,
    verify: bool,
) -> Result<PointWritePreview, String> {
    if json.len() > 65_536 {
        return Err("Write exceeds 64 KiB".into());
    }
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut value = from_json(value);
    if !is_modbus(protocol) {
        value = typed_value(value, &point.data_type)?;
    }
    let read = point.read_request(protocol)?;
    if is_modbus(protocol) {
        let range = point.modbus_range()?;
        if !matches!(range.area.as_str(), "holding" | "coil") {
            return Err("This Modbus area is read-only".into());
        }
        if !matches!(value, DataValue::List(_)) {
            value = DataValue::List(vec![value]);
        }
        let DataValue::List(values) = &value else {
            unreachable!()
        };
        let max = if range.area == "coil" { 1968 } else { 123 };
        if values.len() != range.quantity as usize || values.len() > max {
            return Err("Raw write count must match the point range and Modbus write limit".into());
        }
        if values.iter().any(|v| {
            if range.area == "coil" {
                !matches!(v, DataValue::Boolean(_))
            } else {
                !matches!(v, DataValue::Unsigned(0..=65535))
            }
        }) {
            return Err("Raw writes require bool coils or uint16 registers".into());
        }
    }
    let description = format!(
        "{protocol} / {} / unit {} / {} / raw {json}. One write; no automatic retry.{}",
        point.target,
        point.unit,
        point.data_type,
        if verify {
            " Read-back verifies stored values, not physical actuation."
        } else {
            " Acknowledgment does not prove physical actuation."
        }
    );
    let mut write = read.clone();
    write.operation = OperationKind::Write;
    write.value = Some(value);
    Ok(PointWritePreview {
        write,
        read_back: verify.then_some(read),
        description,
    })
}

fn from_json(value: serde_json::Value) -> DataValue {
    match value {
        serde_json::Value::Null => DataValue::Null,
        serde_json::Value::Bool(v) => DataValue::Boolean(v),
        serde_json::Value::Number(v) => v
            .as_u64()
            .map(DataValue::Unsigned)
            .or_else(|| v.as_i64().map(DataValue::Signed))
            .unwrap_or_else(|| DataValue::Float(v.as_f64().unwrap_or_default())),
        serde_json::Value::String(v) => DataValue::Text(v),
        serde_json::Value::Array(v) => DataValue::List(v.into_iter().map(from_json).collect()),
        serde_json::Value::Object(v) => {
            DataValue::Object(v.into_iter().map(|(k, v)| (k, from_json(v))).collect())
        }
    }
}

fn typed_value(value: DataValue, kind: &str) -> Result<DataValue, String> {
    if let DataValue::List(values) = value {
        if kind == "bytes" {
            return values
                .into_iter()
                .map(|v| match v {
                    DataValue::Unsigned(v) => {
                        u8::try_from(v).map_err(|_| "Byte exceeds uint8".into())
                    }
                    _ => Err("Byte arrays require unsigned integers".into()),
                })
                .collect::<Result<Vec<_>, String>>()
                .map(DataValue::Bytes);
        }
        return values
            .into_iter()
            .map(|v| typed_value(v, kind.trim_end_matches("[]")))
            .collect::<Result<Vec<_>, _>>()
            .map(DataValue::List);
    }
    if matches!(kind, "dint" | "int16" | "int32" | "int64") {
        if let DataValue::Unsigned(v) = value {
            return i64::try_from(v)
                .map(DataValue::Signed)
                .map_err(|_| "Signed write overflow".into());
        }
    }
    if matches!(kind, "real" | "float32" | "float64") {
        #[allow(clippy::cast_precision_loss)]
        return Ok(match value {
            DataValue::Unsigned(v) => DataValue::Float(v as f64),
            DataValue::Signed(v) => DataValue::Float(v as f64),
            v => v,
        });
    }
    Ok(value)
}

pub fn read_back_matches(expected: &DataValue, actual: &DataValue) -> bool {
    match (expected, actual) {
        (DataValue::List(e), DataValue::List(a)) => {
            e.len() == a.len() && e.iter().zip(a).all(|(e, a)| read_back_matches(e, a))
        }
        (DataValue::List(e), a) if e.len() == 1 => read_back_matches(&e[0], a),
        (e, DataValue::List(a)) if a.len() == 1 => read_back_matches(e, &a[0]),
        (DataValue::Signed(e), DataValue::Unsigned(a)) => u64::try_from(*e) == Ok(*a),
        (DataValue::Unsigned(e), DataValue::Signed(a)) => u64::try_from(*a) == Ok(*e),
        _ => expected == actual,
    }
}
