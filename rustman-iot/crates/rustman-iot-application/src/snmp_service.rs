//! Agent authoring policy, independent of transport, storage and widget state.
use crate::snmp_value::{default_value, parse_value, value_kind};
use rustman_iot_api::snmp::service::{
    SnmpAgentDefinition, SnmpAgentPoint, SnmpAgentValue as Value,
};

pub fn empty_agent() -> SnmpAgentDefinition {
    SnmpAgentDefinition {
        bind: std::net::SocketAddr::from(([127, 0, 0, 1], 1161)),
        subtree: "1.3.6.1.4.1".into(),
        points: Vec::new(),
    }
}

/// # Errors
/// Rejects invalid edits atomically; an explicit Save remains separate.
pub fn edit_agent_point(
    definition: &SnmpAgentDefinition,
    oid: &str,
    field: &str,
    text: &str,
) -> Result<SnmpAgentDefinition, String> {
    let mut next = definition.clone();
    let point = next
        .points
        .iter_mut()
        .find(|point| point.oid == oid)
        .ok_or("Point definition changed; reopen the cell")?;
    match field {
        "oid" => point.oid = text.trim().into(),
        "name" => point.name = text.into(),
        "kind" if text != value_kind(&point.value) => {
            point.value = default_value(text)?;
        }
        "kind" => {}
        "seed" => point.value = parse_value(value_kind(&point.value), text)?,
        _ => return Err("Unknown SNMP point field".into()),
    }
    next.validate()?;
    Ok(next)
}

/// # Errors
/// Rejects a full or invalid table without creating a partially configured row.
pub fn add_agent_point(definition: &SnmpAgentDefinition) -> Result<SnmpAgentDefinition, String> {
    let mut next = definition.clone();
    let index = (1..=513)
        .find(|index| {
            !next
                .points
                .iter()
                .any(|p| p.oid == format!("{}.{index}.0", next.subtree))
        })
        .ok_or("SNMP point address budget exhausted")?;
    next.points.push(SnmpAgentPoint {
        oid: format!("{}.{index}.0", next.subtree),
        name: format!("Point {index}"),
        value: Value::Counter64(0),
    });
    next.validate()?;
    Ok(next)
}
