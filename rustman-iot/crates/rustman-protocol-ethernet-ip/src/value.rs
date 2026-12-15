use std::collections::BTreeMap;

use rust_ethernet_ip::{PlcValue, UdtData};
use rustman_iot_api::DataValue;
use rustman_iot_runtime::RuntimeError;

pub(crate) fn from_plc_value(value: PlcValue) -> DataValue {
    match value {
        PlcValue::Bool(value) => DataValue::Boolean(value),
        PlcValue::Sint(value) => DataValue::Signed(i64::from(value)),
        PlcValue::Int(value) => DataValue::Signed(i64::from(value)),
        PlcValue::Dint(value) => DataValue::Signed(i64::from(value)),
        PlcValue::Lint(value) => DataValue::Signed(value),
        PlcValue::Usint(value) => DataValue::Unsigned(u64::from(value)),
        PlcValue::Uint(value) => DataValue::Unsigned(u64::from(value)),
        PlcValue::Udint(value) => DataValue::Unsigned(u64::from(value)),
        PlcValue::Ulint(value) => DataValue::Unsigned(value),
        PlcValue::Real(value) => DataValue::Float(f64::from(value)),
        PlcValue::Lreal(value) => DataValue::Float(value),
        PlcValue::String(value) => DataValue::Text(value),
        PlcValue::Udt(value) => DataValue::Object(BTreeMap::from([
            (
                "symbol_id".into(),
                DataValue::Signed(i64::from(value.symbol_id)),
            ),
            ("data".into(), DataValue::Bytes(value.data)),
        ])),
    }
}

pub(crate) fn to_plc_value(
    value: DataValue,
    data_type: Option<&str>,
) -> Result<PlcValue, RuntimeError> {
    if let Some(data_type) = data_type {
        return to_typed_plc_value(value, data_type);
    }

    match value {
        DataValue::Boolean(value) => Ok(PlcValue::Bool(value)),
        DataValue::Signed(value) => i32::try_from(value)
            .map(PlcValue::Dint)
            .map_err(|_| type_mismatch("dint", "a signed 32-bit integer")),
        DataValue::Unsigned(value) => u32::try_from(value)
            .map(PlcValue::Udint)
            .map_err(|_| type_mismatch("udint", "an unsigned 32-bit integer")),
        DataValue::Float(value) => to_f32(value, "real").map(PlcValue::Real),
        DataValue::Text(value) => Ok(PlcValue::String(value)),
        DataValue::Object(value) => object_to_udt(value),
        DataValue::Bytes(_) | DataValue::List(_) | DataValue::Null => Err(operation_error(
            "EtherNet/IP writes require a scalar or a UDT object",
        )),
    }
}

fn to_typed_plc_value(value: DataValue, data_type: &str) -> Result<PlcValue, RuntimeError> {
    match data_type.trim().to_ascii_lowercase().as_str() {
        "bool" | "boolean" => match value {
            DataValue::Boolean(value) => Ok(PlcValue::Bool(value)),
            _ => Err(type_mismatch(data_type, "a boolean")),
        },
        "sint" | "i8" => signed::<i8>(&value, data_type).map(PlcValue::Sint),
        "int" | "i16" => signed::<i16>(&value, data_type).map(PlcValue::Int),
        "dint" | "i32" => signed::<i32>(&value, data_type).map(PlcValue::Dint),
        "lint" | "i64" => signed::<i64>(&value, data_type).map(PlcValue::Lint),
        "usint" | "u8" => unsigned::<u8>(&value, data_type).map(PlcValue::Usint),
        "uint" | "u16" => unsigned::<u16>(&value, data_type).map(PlcValue::Uint),
        "udint" | "u32" => unsigned::<u32>(&value, data_type).map(PlcValue::Udint),
        "ulint" | "u64" => unsigned::<u64>(&value, data_type).map(PlcValue::Ulint),
        "real" | "f32" => match value {
            DataValue::Float(value) => to_f32(value, data_type).map(PlcValue::Real),
            _ => Err(type_mismatch(data_type, "a floating-point number")),
        },
        "lreal" | "f64" => match value {
            DataValue::Float(value) => Ok(PlcValue::Lreal(value)),
            _ => Err(type_mismatch(data_type, "a floating-point number")),
        },
        "string" | "text" => match value {
            DataValue::Text(value) => Ok(PlcValue::String(value)),
            _ => Err(type_mismatch(data_type, "text")),
        },
        "udt" => match value {
            DataValue::Object(value) => object_to_udt(value),
            _ => Err(type_mismatch(
                data_type,
                "an object with symbol_id and data",
            )),
        },
        _ => Err(operation_error(format!(
            "unsupported EtherNet/IP data type hint '{data_type}'"
        ))),
    }
}

fn signed<T>(value: &DataValue, data_type: &str) -> Result<T, RuntimeError>
where
    T: TryFrom<i64>,
{
    let DataValue::Signed(value) = value else {
        return Err(type_mismatch(data_type, "a signed integer"));
    };
    T::try_from(*value).map_err(|_| type_mismatch(data_type, "an integer in range"))
}

fn unsigned<T>(value: &DataValue, data_type: &str) -> Result<T, RuntimeError>
where
    T: TryFrom<u64>,
{
    let DataValue::Unsigned(value) = value else {
        return Err(type_mismatch(data_type, "an unsigned integer"));
    };
    T::try_from(*value).map_err(|_| type_mismatch(data_type, "an integer in range"))
}

#[allow(clippy::cast_possible_truncation)]
fn to_f32(value: f64, data_type: &str) -> Result<f32, RuntimeError> {
    if !value.is_finite() || value > f64::from(f32::MAX) || value < f64::from(f32::MIN) {
        return Err(type_mismatch(
            data_type,
            "a finite floating-point number in range",
        ));
    }
    Ok(value as f32)
}

fn object_to_udt(mut value: BTreeMap<String, DataValue>) -> Result<PlcValue, RuntimeError> {
    let symbol_id = match value.remove("symbol_id") {
        Some(DataValue::Signed(value)) => {
            i32::try_from(value).map_err(|_| type_mismatch("udt", "a 32-bit symbol_id"))?
        }
        _ => return Err(type_mismatch("udt", "a signed symbol_id")),
    };
    let Some(DataValue::Bytes(data)) = value.remove("data") else {
        return Err(type_mismatch("udt", "a byte-array data field"));
    };
    Ok(PlcValue::Udt(UdtData { symbol_id, data }))
}

fn type_mismatch(data_type: &str, expected: &str) -> RuntimeError {
    operation_error(format!(
        "EtherNet/IP data type '{data_type}' requires {expected}"
    ))
}

fn operation_error(message: impl Into<String>) -> RuntimeError {
    RuntimeError::Operation(message.into())
}
