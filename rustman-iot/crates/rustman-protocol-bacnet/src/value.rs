use std::collections::BTreeMap;

use bacnet_types::primitives::PropertyValue;
use rustman_iot_api::DataValue;
use rustman_iot_runtime::RuntimeError;

pub(crate) fn from_property_value(value: PropertyValue) -> DataValue {
    match value {
        PropertyValue::Null => DataValue::Null,
        PropertyValue::Boolean(value) => DataValue::Boolean(value),
        PropertyValue::Unsigned(value) => DataValue::Unsigned(value),
        PropertyValue::Signed(value) => DataValue::Signed(i64::from(value)),
        PropertyValue::Real(value) => DataValue::Float(f64::from(value)),
        PropertyValue::Double(value) => DataValue::Float(value),
        PropertyValue::OctetString(value) => DataValue::Bytes(value),
        PropertyValue::CharacterString(value) => DataValue::Text(value),
        PropertyValue::BitString { unused_bits, data } => DataValue::Object(BTreeMap::from([
            (
                "unused_bits".into(),
                DataValue::Unsigned(u64::from(unused_bits)),
            ),
            ("data".into(), DataValue::Bytes(data)),
        ])),
        PropertyValue::Enumerated(value) => DataValue::Unsigned(u64::from(value)),
        PropertyValue::Date(value) => DataValue::Object(BTreeMap::from([
            (
                "year_since_1900".into(),
                DataValue::Unsigned(u64::from(value.year)),
            ),
            ("month".into(), DataValue::Unsigned(u64::from(value.month))),
            ("day".into(), DataValue::Unsigned(u64::from(value.day))),
            (
                "day_of_week".into(),
                DataValue::Unsigned(u64::from(value.day_of_week)),
            ),
        ])),
        PropertyValue::Time(value) => DataValue::Object(BTreeMap::from([
            ("hour".into(), DataValue::Unsigned(u64::from(value.hour))),
            (
                "minute".into(),
                DataValue::Unsigned(u64::from(value.minute)),
            ),
            (
                "second".into(),
                DataValue::Unsigned(u64::from(value.second)),
            ),
            (
                "hundredths".into(),
                DataValue::Unsigned(u64::from(value.hundredths)),
            ),
        ])),
        PropertyValue::ObjectIdentifier(value) => DataValue::Object(BTreeMap::from([
            (
                "object_type".into(),
                DataValue::Unsigned(u64::from(value.object_type().to_raw())),
            ),
            (
                "instance".into(),
                DataValue::Unsigned(u64::from(value.instance_number())),
            ),
        ])),
        PropertyValue::List(values) => {
            DataValue::List(values.into_iter().map(from_property_value).collect())
        }
    }
}

pub(crate) fn to_property_value(
    value: DataValue,
    data_type: Option<&str>,
) -> Result<PropertyValue, RuntimeError> {
    if let Some(data_type) = data_type {
        return to_typed_property_value(value, data_type);
    }
    match value {
        DataValue::Null => Ok(PropertyValue::Null),
        DataValue::Boolean(value) => Ok(PropertyValue::Boolean(value)),
        DataValue::Unsigned(value) => Ok(PropertyValue::Unsigned(value)),
        DataValue::Signed(value) => i32::try_from(value)
            .map(PropertyValue::Signed)
            .map_err(|_| type_mismatch("signed", "a signed 32-bit integer")),
        DataValue::Float(value) => to_f32(value, "real").map(PropertyValue::Real),
        DataValue::Text(value) => Ok(PropertyValue::CharacterString(value)),
        DataValue::Bytes(value) => Ok(PropertyValue::OctetString(value)),
        DataValue::List(values) => values
            .into_iter()
            .map(|value| to_property_value(value, None))
            .collect::<Result<Vec<_>, _>>()
            .map(PropertyValue::List),
        DataValue::Object(_) => Err(operation_error(
            "BACnet object values require an explicit supported data type",
        )),
    }
}

fn to_typed_property_value(
    value: DataValue,
    data_type: &str,
) -> Result<PropertyValue, RuntimeError> {
    match data_type.trim().to_ascii_lowercase().as_str() {
        "null" => Ok(PropertyValue::Null),
        "boolean" | "bool" => match value {
            DataValue::Boolean(value) => Ok(PropertyValue::Boolean(value)),
            _ => Err(type_mismatch(data_type, "a boolean")),
        },
        "unsigned" => match value {
            DataValue::Unsigned(value) => Ok(PropertyValue::Unsigned(value)),
            _ => Err(type_mismatch(data_type, "an unsigned integer")),
        },
        "signed" => match value {
            DataValue::Signed(value) => i32::try_from(value)
                .map(PropertyValue::Signed)
                .map_err(|_| type_mismatch(data_type, "a signed 32-bit integer")),
            _ => Err(type_mismatch(data_type, "a signed integer")),
        },
        "real" => match value {
            DataValue::Float(value) => to_f32(value, data_type).map(PropertyValue::Real),
            _ => Err(type_mismatch(data_type, "a floating-point number")),
        },
        "double" => match value {
            DataValue::Float(value) => Ok(PropertyValue::Double(value)),
            _ => Err(type_mismatch(data_type, "a floating-point number")),
        },
        "octet-string" | "bytes" => match value {
            DataValue::Bytes(value) => Ok(PropertyValue::OctetString(value)),
            _ => Err(type_mismatch(data_type, "bytes")),
        },
        "character-string" | "string" | "text" => match value {
            DataValue::Text(value) => Ok(PropertyValue::CharacterString(value)),
            _ => Err(type_mismatch(data_type, "text")),
        },
        "enumerated" | "enum" => match value {
            DataValue::Unsigned(value) => u32::try_from(value)
                .map(PropertyValue::Enumerated)
                .map_err(|_| type_mismatch(data_type, "an unsigned 32-bit integer")),
            _ => Err(type_mismatch(data_type, "an unsigned integer")),
        },
        _ => Err(operation_error(format!(
            "unsupported BACnet data type hint '{data_type}'"
        ))),
    }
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

fn type_mismatch(data_type: &str, expected: &str) -> RuntimeError {
    operation_error(format!(
        "BACnet data type '{data_type}' requires {expected}"
    ))
}

fn operation_error(message: impl Into<String>) -> RuntimeError {
    RuntimeError::Operation(message.into())
}
