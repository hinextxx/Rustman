//! Bounded presentation of upstream values, never a decoder or write payload.
use std::collections::BTreeMap;

use opcua::types::{Variant, VariantTypeId};
use rustman_iot_api::DataValue;

pub struct VariantInspection {
    pub value: DataValue,
    pub data_type: String,
    pub dimensions: Vec<u32>,
    pub limited: bool,
    pub unsupported: bool,
}

/// Inspects already-decoded values with a 64 KiB, 1024-element, 16-level budget.
/// This bounds presentation, not upstream network decoding or allocation.
pub fn inspect(value: Variant) -> VariantInspection {
    let data_type = type_label(&value);
    let dimensions = match &value {
        Variant::Array(array) => array.dimensions.as_ref().filter(|v| v.len() <= 16).cloned(),
        _ => None,
    }
    .unwrap_or_default();
    let mut budget = Budget {
        bytes: 64 * 1024,
        nodes: 1024,
        unsupported: false,
    };
    let result = convert(value, &mut budget, 0);
    VariantInspection {
        data_type,
        dimensions,
        limited: result.is_err(),
        unsupported: budget.unsupported,
        value: result.unwrap_or_else(|()| {
            DataValue::Text(
                "Value exceeds the 64 KiB / 1024-element / 16-level inspection limit".into(),
            )
        }),
    }
}

fn type_label(value: &Variant) -> String {
    match value.type_id() {
        VariantTypeId::Empty => "Empty".into(),
        VariantTypeId::Scalar(kind) => format!("{kind:?}"),
        VariantTypeId::Array(kind, _) => format!("Array<{kind:?}>"),
    }
}

struct Budget {
    bytes: usize,
    nodes: usize,
    unsupported: bool,
}
impl Budget {
    fn charge(&mut self, bytes: usize) -> Result<(), ()> {
        self.bytes = self.bytes.checked_sub(bytes).ok_or(())?;
        Ok(())
    }
    fn text(&mut self, value: Option<&String>) -> Result<DataValue, ()> {
        value.map_or(Ok(DataValue::Null), |value| {
            self.charge(value.len())?;
            Ok(DataValue::Text(value.clone()))
        })
    }
}

fn convert(value: Variant, budget: &mut Budget, depth: usize) -> Result<DataValue, ()> {
    if depth > 16 {
        return Err(());
    }
    budget.nodes = budget.nodes.checked_sub(1).ok_or(())?;
    budget.charge(32)?;
    Ok(match value {
        Variant::Empty => DataValue::Null,
        Variant::Boolean(v) => DataValue::Boolean(v),
        Variant::SByte(v) => DataValue::Signed(i64::from(v)),
        Variant::Int16(v) => DataValue::Signed(i64::from(v)),
        Variant::Int32(v) => DataValue::Signed(i64::from(v)),
        Variant::Int64(v) => DataValue::Signed(v),
        Variant::Byte(v) => DataValue::Unsigned(u64::from(v)),
        Variant::UInt16(v) => DataValue::Unsigned(u64::from(v)),
        Variant::UInt32(v) => DataValue::Unsigned(u64::from(v)),
        Variant::UInt64(v) => DataValue::Unsigned(v),
        Variant::Float(v) => DataValue::Float(f64::from(v)),
        Variant::Double(v) => DataValue::Float(v),
        Variant::String(v) => budget.text(v.value().as_ref())?,
        Variant::ByteString(v) => match v.value {
            Some(v) => {
                budget.charge(v.len())?;
                DataValue::Bytes(v)
            }
            None => DataValue::Null,
        },
        Variant::DateTime(v) => DataValue::Text(v.to_string()),
        Variant::Guid(v) => DataValue::Text(v.to_string()),
        Variant::StatusCode(v) => DataValue::Text(v.to_string()),
        Variant::LocalizedText(v) => DataValue::Object(BTreeMap::from([
            ("locale".into(), budget.text(v.locale.value().as_ref())?),
            ("text".into(), budget.text(v.text.value().as_ref())?),
        ])),
        Variant::QualifiedName(v) => DataValue::Object(BTreeMap::from([
            (
                "namespace_index".into(),
                DataValue::Unsigned(u64::from(v.namespace_index)),
            ),
            ("name".into(), budget.text(v.name.value().as_ref())?),
        ])),
        Variant::Variant(v) => convert(*v, budget, depth + 1)?,
        Variant::Array(v) => {
            if v.dimensions.as_ref().is_some_and(|d| d.len() > 16) || v.values.len() > budget.nodes
            {
                return Err(());
            }
            DataValue::List(
                v.values
                    .into_iter()
                    .map(|v| convert(v, budget, depth + 1))
                    .collect::<Result<_, _>>()?,
            )
        }
        v => {
            budget.unsupported = true;
            DataValue::Text(format!(
                "Unsupported OPC UA {}: body not decoded or displayed",
                type_label(&v)
            ))
        }
    })
}
