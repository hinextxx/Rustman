use rustman_iot_api::DataValue;
use rustman_iot_runtime::{Result, RuntimeError};

use crate::target::S7DataType;

pub fn decode_values(data: &[u8], data_type: S7DataType, quantity: usize) -> Result<DataValue> {
    if data_type == S7DataType::Bytes {
        return Ok(DataValue::Bytes(data.to_vec()));
    }
    let expected = data_type
        .width()
        .checked_mul(quantity)
        .ok_or_else(|| RuntimeError::Operation("Siemens S7 read quantity is too large".into()))?;
    if data.len() != expected {
        return Err(RuntimeError::Operation(format!(
            "Siemens S7 response has {} bytes, expected {expected}",
            data.len()
        )));
    }
    let values = data
        .chunks_exact(data_type.width())
        .map(|chunk| decode_scalar(chunk, data_type))
        .collect::<Result<Vec<_>>>()?;
    if quantity == 1 {
        Ok(values.into_iter().next().expect("one decoded value"))
    } else {
        Ok(DataValue::List(values))
    }
}

pub fn encode_values(value: DataValue, data_type: S7DataType) -> Result<Vec<u8>> {
    if data_type == S7DataType::Bytes {
        return match value {
            DataValue::Bytes(value) => Ok(value),
            DataValue::List(values) => values.iter().map(unsigned_u8).collect::<Result<Vec<_>>>(),
            _ => Err(type_error(data_type)),
        };
    }
    match value {
        DataValue::List(values) => {
            let mut encoded = Vec::with_capacity(values.len() * data_type.width());
            for value in values {
                encoded.extend(encode_scalar(value, data_type)?);
            }
            Ok(encoded)
        }
        value => encode_scalar(value, data_type),
    }
}

fn decode_scalar(data: &[u8], data_type: S7DataType) -> Result<DataValue> {
    Ok(match data_type {
        S7DataType::Bool => DataValue::Boolean(data[0] != 0),
        S7DataType::Byte => DataValue::Unsigned(u64::from(data[0])),
        S7DataType::UInt16 => {
            DataValue::Unsigned(u64::from(u16::from_be_bytes([data[0], data[1]])))
        }
        S7DataType::Int16 => DataValue::Signed(i64::from(i16::from_be_bytes([data[0], data[1]]))),
        S7DataType::UInt32 => DataValue::Unsigned(u64::from(u32::from_be_bytes([
            data[0], data[1], data[2], data[3],
        ]))),
        S7DataType::Int32 => DataValue::Signed(i64::from(i32::from_be_bytes([
            data[0], data[1], data[2], data[3],
        ]))),
        S7DataType::Float32 => DataValue::Float(f64::from(f32::from_be_bytes([
            data[0], data[1], data[2], data[3],
        ]))),
        S7DataType::Float64 => DataValue::Float(f64::from_be_bytes([
            data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7],
        ])),
        S7DataType::Bytes => return Err(type_error(data_type)),
    })
}

fn encode_scalar(value: DataValue, data_type: S7DataType) -> Result<Vec<u8>> {
    Ok(match (data_type, value) {
        (S7DataType::Bool, DataValue::Boolean(value)) => vec![u8::from(value)],
        (S7DataType::Byte, value) => vec![unsigned_u8(&value)?],
        (S7DataType::UInt16, DataValue::Unsigned(value)) => u16::try_from(value)
            .map_err(|_| range_error("uint16"))?
            .to_be_bytes()
            .to_vec(),
        (S7DataType::Int16, DataValue::Signed(value)) => i16::try_from(value)
            .map_err(|_| range_error("int16"))?
            .to_be_bytes()
            .to_vec(),
        (S7DataType::UInt32, DataValue::Unsigned(value)) => u32::try_from(value)
            .map_err(|_| range_error("uint32"))?
            .to_be_bytes()
            .to_vec(),
        (S7DataType::Int32, DataValue::Signed(value)) => i32::try_from(value)
            .map_err(|_| range_error("int32"))?
            .to_be_bytes()
            .to_vec(),
        (S7DataType::Float32, DataValue::Float(value)) => {
            if !value.is_finite() || value < f64::from(f32::MIN) || value > f64::from(f32::MAX) {
                return Err(range_error("float32"));
            }
            f64_to_f32(value).to_be_bytes().to_vec()
        }
        (S7DataType::Float64, DataValue::Float(value)) if value.is_finite() => {
            value.to_be_bytes().to_vec()
        }
        (data_type, _) => return Err(type_error(data_type)),
    })
}

#[allow(clippy::cast_possible_truncation)]
fn f64_to_f32(value: f64) -> f32 {
    value as f32
}

fn unsigned_u8(value: &DataValue) -> Result<u8> {
    let DataValue::Unsigned(value) = value else {
        return Err(RuntimeError::Operation(
            "Siemens S7 byte values must be unsigned integers".into(),
        ));
    };
    u8::try_from(*value).map_err(|_| range_error("byte"))
}

fn type_error(data_type: S7DataType) -> RuntimeError {
    RuntimeError::Operation(format!(
        "value does not match Siemens S7 data type {data_type:?}"
    ))
}

fn range_error(data_type: &str) -> RuntimeError {
    RuntimeError::Operation(format!("value is outside the Siemens S7 {data_type} range"))
}
