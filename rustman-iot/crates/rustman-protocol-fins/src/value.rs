use rustman_iot_api::DataValue;
use rustman_iot_runtime::{Result, RuntimeError};

use crate::target::FinsDataType;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FinsWordOrder {
    Abcd,
    Badc,
    #[default]
    Cdab,
    Dcba,
}

impl FinsWordOrder {
    /// Parses the common four-letter industrial byte/word-order notation.
    ///
    /// # Errors
    ///
    /// Returns an error when the order is unsupported.
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "abcd" | "big-endian" | "big" => Ok(Self::Abcd),
            "badc" | "byte-swap" => Ok(Self::Badc),
            "cdab" | "word-swap" => Ok(Self::Cdab),
            "dcba" | "little-endian" | "little" => Ok(Self::Dcba),
            other => Err(RuntimeError::Operation(format!(
                "unsupported Omron FINS word order '{other}'"
            ))),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Abcd => "ABCD",
            Self::Badc => "BADC",
            Self::Cdab => "CDAB",
            Self::Dcba => "DCBA",
        }
    }

    fn reorder(self, bytes: &mut [u8]) {
        match self {
            Self::Abcd => {}
            Self::Badc => {
                for word in bytes.chunks_exact_mut(2) {
                    word.swap(0, 1);
                }
            }
            Self::Cdab => {
                let mut words = bytes
                    .chunks_exact(2)
                    .map(|word| [word[0], word[1]])
                    .collect::<Vec<_>>();
                words.reverse();
                for (output, word) in bytes.chunks_exact_mut(2).zip(words) {
                    output.copy_from_slice(&word);
                }
            }
            Self::Dcba => bytes.reverse(),
        }
    }
}

pub fn decode_values(
    bytes: &[u8],
    data_type: FinsDataType,
    quantity: usize,
    word_order: FinsWordOrder,
) -> Result<DataValue> {
    if data_type == FinsDataType::Bool {
        return Err(RuntimeError::Operation(
            "Omron FINS bool values use bit access".into(),
        ));
    }
    if data_type == FinsDataType::Bytes {
        return Ok(DataValue::Bytes(bytes.to_vec()));
    }
    let expected = data_type
        .width()
        .checked_mul(quantity)
        .ok_or_else(|| RuntimeError::Operation("Omron FINS read is too large".into()))?;
    if bytes.len() != expected {
        return Err(RuntimeError::Operation(format!(
            "Omron FINS response contained {} bytes; expected {expected}",
            bytes.len()
        )));
    }
    let values = bytes
        .chunks_exact(data_type.width())
        .map(|chunk| decode_scalar(chunk, data_type, word_order))
        .collect::<Result<Vec<_>>>()?;
    if quantity == 1 {
        Ok(values.into_iter().next().expect("one decoded FINS value"))
    } else {
        Ok(DataValue::List(values))
    }
}

pub fn encode_values(
    value: DataValue,
    data_type: FinsDataType,
    word_order: FinsWordOrder,
) -> Result<Vec<u8>> {
    if data_type == FinsDataType::Bool {
        return Err(RuntimeError::Operation(
            "Omron FINS bool values use bit access".into(),
        ));
    }
    if data_type == FinsDataType::Bytes {
        let DataValue::Bytes(bytes) = value else {
            return Err(RuntimeError::Operation(
                "Omron FINS raw writes require a byte array".into(),
            ));
        };
        if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
            return Err(RuntimeError::Operation(
                "Omron FINS raw writes require a non-empty even number of bytes".into(),
            ));
        }
        return Ok(bytes);
    }
    match value {
        DataValue::List(values) => {
            if values.is_empty() {
                return Err(RuntimeError::Operation(
                    "Omron FINS writes require at least one value".into(),
                ));
            }
            values
                .into_iter()
                .map(|value| encode_scalar(value, data_type, word_order))
                .collect::<Result<Vec<_>>>()
                .map(|values| values.into_iter().flatten().collect())
        }
        value => encode_scalar(value, data_type, word_order),
    }
}

fn decode_scalar(
    bytes: &[u8],
    data_type: FinsDataType,
    word_order: FinsWordOrder,
) -> Result<DataValue> {
    let mut canonical = bytes.to_vec();
    word_order.reorder(&mut canonical);
    match data_type {
        FinsDataType::UInt16 => Ok(DataValue::Unsigned(u64::from(u16::from_be_bytes(array(
            &canonical,
        )?)))),
        FinsDataType::Int16 => Ok(DataValue::Signed(i64::from(i16::from_be_bytes(array(
            &canonical,
        )?)))),
        FinsDataType::UInt32 => Ok(DataValue::Unsigned(u64::from(u32::from_be_bytes(array(
            &canonical,
        )?)))),
        FinsDataType::Int32 => Ok(DataValue::Signed(i64::from(i32::from_be_bytes(array(
            &canonical,
        )?)))),
        FinsDataType::UInt64 => Ok(DataValue::Unsigned(u64::from_be_bytes(array(&canonical)?))),
        FinsDataType::Int64 => Ok(DataValue::Signed(i64::from_be_bytes(array(&canonical)?))),
        FinsDataType::Float32 => Ok(DataValue::Float(f64::from(f32::from_be_bytes(array(
            &canonical,
        )?)))),
        FinsDataType::Float64 => Ok(DataValue::Float(f64::from_be_bytes(array(&canonical)?))),
        FinsDataType::Bool | FinsDataType::Bytes => Err(RuntimeError::Operation(
            "invalid typed Omron FINS decode request".into(),
        )),
    }
}

fn encode_scalar(
    value: DataValue,
    data_type: FinsDataType,
    word_order: FinsWordOrder,
) -> Result<Vec<u8>> {
    let mut bytes = match (data_type, value) {
        (FinsDataType::UInt16, DataValue::Unsigned(value)) => u16::try_from(value)
            .map(u16::to_be_bytes)
            .map(Vec::from)
            .map_err(|_| out_of_range(data_type))?,
        (FinsDataType::Int16, DataValue::Signed(value)) => i16::try_from(value)
            .map(i16::to_be_bytes)
            .map(Vec::from)
            .map_err(|_| out_of_range(data_type))?,
        (FinsDataType::UInt32, DataValue::Unsigned(value)) => u32::try_from(value)
            .map(u32::to_be_bytes)
            .map(Vec::from)
            .map_err(|_| out_of_range(data_type))?,
        (FinsDataType::Int32, DataValue::Signed(value)) => i32::try_from(value)
            .map(i32::to_be_bytes)
            .map(Vec::from)
            .map_err(|_| out_of_range(data_type))?,
        (FinsDataType::UInt64, DataValue::Unsigned(value)) => value.to_be_bytes().to_vec(),
        (FinsDataType::Int64, DataValue::Signed(value)) => value.to_be_bytes().to_vec(),
        (FinsDataType::Float32, DataValue::Float(value)) if value.is_finite() => {
            let converted = f64_to_f32(value);
            if !converted.is_finite() {
                return Err(out_of_range(data_type));
            }
            converted.to_be_bytes().to_vec()
        }
        (FinsDataType::Float64, DataValue::Float(value)) if value.is_finite() => {
            value.to_be_bytes().to_vec()
        }
        (data_type, _) => {
            return Err(RuntimeError::Operation(format!(
                "Omron FINS value does not match {data_type:?}"
            )))
        }
    };
    word_order.reorder(&mut bytes);
    Ok(bytes)
}

#[allow(clippy::cast_possible_truncation)]
fn f64_to_f32(value: f64) -> f32 {
    value as f32
}

fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N]> {
    bytes.try_into().map_err(|_| {
        RuntimeError::Operation(format!(
            "Omron FINS value contained {} bytes; expected {N}",
            bytes.len()
        ))
    })
}

fn out_of_range(data_type: FinsDataType) -> RuntimeError {
    RuntimeError::Operation(format!(
        "Omron FINS value is out of range for {data_type:?}"
    ))
}
