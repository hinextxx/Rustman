use opcua::types::{Array, ByteString, Variant};
use rustman_iot_api::DataValue;
use rustman_iot_runtime::RuntimeError;

pub(crate) fn from_variant(value: Variant) -> DataValue {
    crate::inspection::inspect(value).value
}

pub(crate) fn to_variant(
    value: DataValue,
    data_type: Option<&str>,
) -> Result<Variant, RuntimeError> {
    if let Some(data_type) = data_type {
        return to_typed_variant(value, data_type);
    }

    match value {
        DataValue::Boolean(value) => Ok(value.into()),
        DataValue::Unsigned(value) => Ok(value.into()),
        DataValue::Signed(value) => Ok(value.into()),
        DataValue::Float(value) => Ok(value.into()),
        DataValue::Text(value) => Ok(value.into()),
        DataValue::Bytes(value) => Ok(ByteString::from(value).into()),
        DataValue::List(values) => list_to_variant(values, None),
        DataValue::Null => Ok(Variant::Empty),
        DataValue::Object(_) => Err(operation_error(
            "OPC UA writes do not support object values; use a scalar or homogeneous list",
        )),
    }
}

fn to_typed_variant(value: DataValue, data_type: &str) -> Result<Variant, RuntimeError> {
    let normalized = data_type.trim().to_ascii_lowercase();
    if let DataValue::List(values) = value {
        return list_to_variant(values, Some(&normalized));
    }

    match normalized.as_str() {
        "bool" | "boolean" => match value {
            DataValue::Boolean(value) => Ok(value.into()),
            _ => Err(type_mismatch(data_type, "a boolean")),
        },
        "sbyte" | "i8" => signed_variant::<i8>(&value, data_type),
        "byte" | "u8" => unsigned_variant::<u8>(&value, data_type),
        "int16" | "i16" => signed_variant::<i16>(&value, data_type),
        "uint16" | "u16" => unsigned_variant::<u16>(&value, data_type),
        "int32" | "i32" => signed_variant::<i32>(&value, data_type),
        "uint32" | "u32" => unsigned_variant::<u32>(&value, data_type),
        "int64" | "i64" => signed_variant::<i64>(&value, data_type),
        "uint64" | "u64" => unsigned_variant::<u64>(&value, data_type),
        "float" | "f32" => match value {
            DataValue::Float(value) => f32_variant(value, data_type),
            _ => Err(type_mismatch(data_type, "a floating-point number")),
        },
        "double" | "f64" => match value {
            DataValue::Float(value) => Ok(value.into()),
            _ => Err(type_mismatch(data_type, "a floating-point number")),
        },
        "string" | "text" => match value {
            DataValue::Text(value) => Ok(value.into()),
            _ => Err(type_mismatch(data_type, "text")),
        },
        "bytes" | "byte_string" | "bytestring" => match value {
            DataValue::Bytes(value) => Ok(ByteString::from(value).into()),
            _ => Err(type_mismatch(data_type, "bytes")),
        },
        _ => Err(operation_error(format!(
            "unsupported OPC UA data type hint '{data_type}'"
        ))),
    }
}

fn list_to_variant(
    values: Vec<DataValue>,
    data_type: Option<&str>,
) -> Result<Variant, RuntimeError> {
    if values.is_empty() {
        return Err(operation_error(
            "OPC UA arrays must contain at least one value so their type is known",
        ));
    }
    let variants = values
        .into_iter()
        .map(|value| to_variant(value, data_type))
        .collect::<Result<Vec<_>, _>>()?;
    let opcua::types::VariantTypeId::Scalar(value_type) = variants[0].type_id() else {
        return Err(operation_error(
            "OPC UA arrays must contain homogeneous scalar values",
        ));
    };
    Array::new(value_type, variants)
        .map(Box::new)
        .map(Variant::Array)
        .map_err(|error| operation_error(error.to_string()))
}

fn signed_variant<T>(value: &DataValue, data_type: &str) -> Result<Variant, RuntimeError>
where
    T: TryFrom<i64> + Into<Variant>,
{
    let DataValue::Signed(value) = value else {
        return Err(type_mismatch(data_type, "a signed integer"));
    };
    T::try_from(*value)
        .map(Into::into)
        .map_err(|_| type_mismatch(data_type, "an integer in range"))
}

fn unsigned_variant<T>(value: &DataValue, data_type: &str) -> Result<Variant, RuntimeError>
where
    T: TryFrom<u64> + Into<Variant>,
{
    let DataValue::Unsigned(value) = value else {
        return Err(type_mismatch(data_type, "an unsigned integer"));
    };
    T::try_from(*value)
        .map(Into::into)
        .map_err(|_| type_mismatch(data_type, "an integer in range"))
}

#[allow(clippy::cast_possible_truncation)]
fn f32_variant(value: f64, data_type: &str) -> Result<Variant, RuntimeError> {
    if value.is_finite() && (value > f64::from(f32::MAX) || value < f64::from(f32::MIN)) {
        return Err(type_mismatch(data_type, "a floating-point number in range"));
    }
    Ok(Variant::Float(value as f32))
}

fn type_mismatch(data_type: &str, expected: &str) -> RuntimeError {
    operation_error(format!(
        "OPC UA data type '{data_type}' requires {expected}"
    ))
}

fn operation_error(message: impl Into<String>) -> RuntimeError {
    RuntimeError::Operation(message.into())
}
