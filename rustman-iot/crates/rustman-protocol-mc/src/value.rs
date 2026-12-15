use rustman_iot_api::DataValue;
use rustman_iot_runtime::{Result, RuntimeError};

use crate::target::McDataType;

pub fn decode_bits(values: Vec<bool>) -> DataValue {
    collapse(values.into_iter().map(DataValue::Boolean).collect())
}

pub fn decode_words(values: Vec<u16>, data_type: McDataType, quantity: usize) -> Result<DataValue> {
    if data_type == McDataType::Bytes {
        return Ok(DataValue::Bytes(
            values.into_iter().flat_map(u16::to_le_bytes).collect(),
        ));
    }
    let words_per_value = data_type.words();
    let expected = words_per_value
        .checked_mul(quantity)
        .ok_or_else(|| RuntimeError::Operation("Mitsubishi MC read is too large".into()))?;
    if values.len() != expected {
        return Err(RuntimeError::Operation(format!(
            "Mitsubishi MC response contained {} words; expected {expected}",
            values.len()
        )));
    }
    let decoded = values
        .chunks_exact(words_per_value)
        .map(|words| decode_scalar(words, data_type))
        .collect::<Result<Vec<_>>>()?;
    Ok(collapse(decoded))
}

pub fn encode_bits(value: &DataValue) -> Result<Vec<bool>> {
    match value {
        DataValue::Boolean(value) => Ok(vec![*value]),
        DataValue::List(values) if !values.is_empty() => values
            .iter()
            .map(|value| match value {
                DataValue::Boolean(value) => Ok(*value),
                _ => Err(RuntimeError::Operation(
                    "Mitsubishi MC bit writes require boolean values".into(),
                )),
            })
            .collect(),
        _ => Err(RuntimeError::Operation(
            "Mitsubishi MC bit writes require a boolean or non-empty boolean list".into(),
        )),
    }
}

pub fn encode_words(value: &DataValue, data_type: McDataType) -> Result<Vec<u16>> {
    if data_type == McDataType::Bytes {
        let DataValue::Bytes(bytes) = value else {
            return Err(RuntimeError::Operation(
                "Mitsubishi MC raw writes require a byte array".into(),
            ));
        };
        if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
            return Err(RuntimeError::Operation(
                "Mitsubishi MC raw writes require a non-empty even number of bytes".into(),
            ));
        }
        return Ok(bytes
            .as_chunks::<2>().0
            .iter().copied()
            .map(u16::from_le_bytes)
            .collect());
    }
    match value {
        DataValue::List(values) if !values.is_empty() => values
            .iter()
            .map(|value| encode_scalar(value, data_type))
            .collect::<Result<Vec<_>>>()
            .map(|values| values.into_iter().flatten().collect()),
        DataValue::List(_) => Err(RuntimeError::Operation(
            "Mitsubishi MC writes require at least one value".into(),
        )),
        value => encode_scalar(value, data_type),
    }
}

fn decode_scalar(words: &[u16], data_type: McDataType) -> Result<DataValue> {
    let mut bytes = Vec::with_capacity(words.len() * 2);
    bytes.extend(words.iter().flat_map(|word| word.to_le_bytes()));
    match data_type {
        McDataType::UInt16 => Ok(DataValue::Unsigned(u64::from(words[0]))),
        McDataType::Int16 => Ok(DataValue::Signed(i64::from(words[0].cast_signed()))),
        McDataType::UInt32 => Ok(DataValue::Unsigned(u64::from(u32::from_le_bytes(array(
            &bytes,
        )?)))),
        McDataType::Int32 => Ok(DataValue::Signed(i64::from(i32::from_le_bytes(array(
            &bytes,
        )?)))),
        McDataType::UInt64 => Ok(DataValue::Unsigned(u64::from_le_bytes(array(&bytes)?))),
        McDataType::Int64 => Ok(DataValue::Signed(i64::from_le_bytes(array(&bytes)?))),
        McDataType::Float32 => Ok(DataValue::Float(f64::from(f32::from_le_bytes(array(
            &bytes,
        )?)))),
        McDataType::Float64 => Ok(DataValue::Float(f64::from_le_bytes(array(&bytes)?))),
        McDataType::Bool | McDataType::Bytes => Err(RuntimeError::Operation(
            "invalid typed Mitsubishi MC decode request".into(),
        )),
    }
}

fn encode_scalar(value: &DataValue, data_type: McDataType) -> Result<Vec<u16>> {
    let bytes = match (data_type, value) {
        (McDataType::UInt16, DataValue::Unsigned(value)) => u16::try_from(*value)
            .map(u16::to_le_bytes)
            .map(Vec::from)
            .map_err(|_| out_of_range(data_type))?,
        (McDataType::Int16, DataValue::Signed(value)) => i16::try_from(*value)
            .map(i16::to_le_bytes)
            .map(Vec::from)
            .map_err(|_| out_of_range(data_type))?,
        (McDataType::UInt32, DataValue::Unsigned(value)) => u32::try_from(*value)
            .map(u32::to_le_bytes)
            .map(Vec::from)
            .map_err(|_| out_of_range(data_type))?,
        (McDataType::Int32, DataValue::Signed(value)) => i32::try_from(*value)
            .map(i32::to_le_bytes)
            .map(Vec::from)
            .map_err(|_| out_of_range(data_type))?,
        (McDataType::UInt64, DataValue::Unsigned(value)) => value.to_le_bytes().to_vec(),
        (McDataType::Int64, DataValue::Signed(value)) => value.to_le_bytes().to_vec(),
        (McDataType::Float32, DataValue::Float(value)) if value.is_finite() => {
            let converted = f64_to_f32(*value);
            if !converted.is_finite() {
                return Err(out_of_range(data_type));
            }
            converted.to_le_bytes().to_vec()
        }
        (McDataType::Float64, DataValue::Float(value)) if value.is_finite() => {
            value.to_le_bytes().to_vec()
        }
        (data_type, _) => {
            return Err(RuntimeError::Operation(format!(
                "Mitsubishi MC value does not match {data_type:?}"
            )))
        }
    };
    Ok(bytes
        .as_chunks::<2>().0
        .iter().copied()
        .map(u16::from_le_bytes)
        .collect())
}

fn collapse(mut values: Vec<DataValue>) -> DataValue {
    if values.len() == 1 {
        values.pop().expect("one Mitsubishi MC value")
    } else {
        DataValue::List(values)
    }
}

#[allow(clippy::cast_possible_truncation)]
fn f64_to_f32(value: f64) -> f32 {
    value as f32
}

fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N]> {
    bytes.try_into().map_err(|_| {
        RuntimeError::Operation(format!(
            "Mitsubishi MC value contained {} bytes; expected {N}",
            bytes.len()
        ))
    })
}

fn out_of_range(data_type: McDataType) -> RuntimeError {
    RuntimeError::Operation(format!(
        "Mitsubishi MC value is out of range for {data_type:?}"
    ))
}
