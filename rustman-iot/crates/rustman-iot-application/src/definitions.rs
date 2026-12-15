//! Editable simulator point definitions, separate from remote client point lists.
#![allow(clippy::implicit_hasher)] // Selection APIs mirror the GUI's HashSet<String>.

use std::collections::HashSet;

use rustman_iot_api::{
    simulation::{SimulationCapabilities, SimulationRule, MAX_SIMULATION_POINTS},
    DataValue,
};
use serde::{Deserialize, Serialize};

use crate::simulation::Generator;

pub mod projection;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PointDefinition {
    pub id: String,
    pub device_id: String,
    pub name: String,
    pub target: String,
    pub data_type: String,
    pub value: String,
    pub writable: bool,
    pub enabled: bool,
    pub simulation: SimulationRule,
}

impl Default for PointDefinition {
    fn default() -> Self {
        Self {
            simulation: SimulationRule::default(),
            id: "point-1".into(),
            device_id: "device".into(),
            name: "Data point".into(),
            target: "0".into(),
            data_type: "uint16".into(),
            value: "0".into(),
            writable: true,
            enabled: true,
        }
    }
}

/// Parses editable values using the existing Rustman simulator draft syntax.
///
/// # Errors
/// Rejects unsupported types, malformed values, empty arrays/bytes and non-finite numbers.
pub fn parse_value(data_type: &str, input: &str) -> Result<DataValue, String> {
    let normalized = data_type.trim().to_ascii_lowercase();
    let input = input.trim();
    if let Some(element_type) = normalized.strip_suffix("[]") {
        let values = serde_json::from_str::<Vec<serde_json::Value>>(input)
            .map_err(|_| format!("{data_type} simulator values must be a JSON array"))?;
        if values.is_empty() {
            return Err(format!("{data_type} simulator values cannot be empty"));
        }
        return values
            .into_iter()
            .map(|value| {
                let value = match value {
                    serde_json::Value::String(value) => value,
                    value => value.to_string(),
                };
                parse_value(element_type, &value)
            })
            .collect::<Result<Vec<_>, _>>()
            .map(DataValue::List);
    }
    match normalized.as_str() {
        "bool" | "boolean" | "bit" => input
            .parse::<bool>()
            .map(DataValue::Boolean)
            .map_err(|_| "Boolean simulator values must be true or false".into()),
        "sbyte" | "int8" | "i8" | "int" | "int16" | "i16" | "dint" | "int32" | "i32" | "int64"
        | "i64" | "signed" => input
            .parse::<i64>()
            .map(DataValue::Signed)
            .map_err(|_| format!("{data_type} simulator value must be a signed integer")),
        "double-point" | "byte" | "u8" | "word" | "uint" | "uint16" | "u16" | "udint"
        | "uint32" | "u32" | "uint64" | "u64" | "unsigned" | "enumerated" => input
            .parse::<u64>()
            .map(DataValue::Unsigned)
            .map_err(|_| format!("{data_type} simulator value must be an unsigned integer")),
        "real" | "float" | "float32" | "f32" | "double" | "lreal" | "float64" | "f64" => input
            .parse::<f64>()
            .map_err(|_| format!("{data_type} simulator value must be a number"))
            .and_then(|value| {
                value
                    .is_finite()
                    .then_some(DataValue::Float(value))
                    .ok_or_else(|| format!("{data_type} simulator value must be finite"))
            }),
        "string" | "text" | "character_string" | "character-string" => {
            Ok(DataValue::Text(input.to_string()))
        }
        "bytes" | "byte_string" | "byte-string" | "bytestring" | "octet_string"
        | "octet-string" | "raw" | "udt" => {
            let bytes = input
                .split([',', ' ', '\n', '\t'])
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    let (value, hexadecimal) = value
                        .strip_prefix("0x")
                        .or_else(|| value.strip_prefix("0X"))
                        .map_or((value, false), |value| (value, true));
                    if hexadecimal
                        || (value.len() <= 2
                            && value
                                .chars()
                                .any(|character| character.is_ascii_alphabetic()))
                    {
                        u8::from_str_radix(value, 16)
                    } else {
                        value.parse::<u8>()
                    }
                    .map_err(|_| format!("Simulator byte '{value}' must be between 0 and 255"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            (!bytes.is_empty())
                .then_some(DataValue::Bytes(bytes))
                .ok_or_else(|| "Byte simulator values cannot be empty".into())
        }
        _ => Err(format!("Unsupported simulator data type: {data_type}")),
    }
}

/// Checks the combined simulator table size without overflowing.
///
/// # Errors
/// Rejects counts exceeding the shared simulator point limit.
pub fn validate_count(existing: usize, added: usize) -> Result<(), String> {
    if existing
        .checked_add(added)
        .is_none_or(|count| count > MAX_SIMULATION_POINTS)
    {
        return Err(format!(
            "Simulator definitions cannot exceed the {MAX_SIMULATION_POINTS}-point limit"
        ));
    }
    Ok(())
}

/// Validates the whole table, including disabled rows; an empty table is valid.
/// Protocol uses the simulator profile key (for example, `iec104` or `dlt645`).
/// Targets remain opaque here: protocol adapters own address interpretation.
///
/// # Errors
/// Rejects oversized tables, missing fields, duplicate IDs, invalid values/rules,
/// and writable DL/T645 definitions. Row errors include a one-based row and ID.
pub fn validate_points(protocol: &str, points: &[PointDefinition]) -> Result<(), String> {
    validate_count(points.len(), 0)?;
    let capabilities = SimulationCapabilities::for_protocol(protocol);
    let minimum_interval = capabilities.as_ref().map_or(100, |caps| caps.minimum_interval_ms);
    let mut ids = HashSet::new();
    for (index, point) in points.iter().enumerate() {
        let id = if point.id.trim().is_empty() {
            "<missing id>"
        } else {
            point.id.as_str()
        };
        let row = format!("Row {} ({id})", index + 1);
        for (field, value) in [
            ("id", &point.id),
            ("device", &point.device_id),
            ("name", &point.name),
            ("target", &point.target),
            ("type", &point.data_type),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{row}: {field} is required"));
            }
        }
        if !ids.insert(point.id.as_str()) {
            return Err(format!("{row}: Duplicate simulator data point id"));
        }
        if protocol == "dlt645" && point.writable {
            return Err(format!("{row}: DL/T645 data points cannot be writable"));
        }
        if protocol == "bacnet" && !point.writable && point.simulation != SimulationRule::Static {
            return Err(format!("{row}: BACnet generation currently requires a writable value object"));
        }
        let initial = parse_value(&point.data_type, &point.value)
            .map_err(|error| format!("{row}: {error}"))?;
        if protocol == "dlt645" && point.data_type == "float64" {
            if let DataValue::Float(value) = &initial {
                crate::simulation::energy::validate(*value, &point.simulation).map_err(|e| format!("{row}: {e}"))?;
            }
        }
        if point.simulation != SimulationRule::Static && capabilities.as_ref()
            .is_none_or(|caps| !caps.supports(&point.data_type, &point.simulation))
        {
            return Err(format!("{row}: {protocol} does not support this rule/type/interval combination ({}, minimum {minimum_interval} ms for qualified rules)", point.data_type));
        }
        crate::simulation::editor::RulePolicy::for_point(protocol, &point.data_type, point.writable)
            .validate(&point.simulation).map_err(|error| format!("{row}: {error}"))?;
        Generator::new(
            &point.data_type,
            initial,
            &point.simulation,
            minimum_interval,
        )
        .map_err(|error| format!("{row}: {error}"))?;
    }
    Ok(())
}

#[derive(Default, Clone)]
pub struct Patch {
    pub enabled: Option<bool>,
    pub device_id: Option<String>,
    pub simulation: Option<SimulationRule>,
}

/// Appends a validated new row with a collision-safe ID.
///
/// # Errors
/// Rejects invalid candidates and capacity violations without mutating input.
pub fn added(points: &[PointDefinition], mut point: PointDefinition, protocol: &str) -> Result<Vec<PointDefinition>, String> {
    validate_count(points.len(), 1)?;
    let mut ids = points.iter().map(|p| p.id.clone()).collect();
    point.id = unique_copy(&point.id, "-", &mut ids);
    let mut result = points.to_vec();
    result.push(point);
    validate_points(protocol, &result)?;
    Ok(result)
}

/// Replaces one explicitly identified definition without changing its identity.
///
/// # Errors
/// Rejects stale/ambiguous IDs or invalid complete candidate tables.
pub fn replaced(points: &[PointDefinition], id: &str, mut point: PointDefinition, protocol: &str) -> Result<Vec<PointDefinition>, String> {
    validate_selection(points, &HashSet::from([id.to_string()]))?;
    point.id = id.to_string();
    let mut result = points.to_vec();
    *result.iter_mut().find(|p| p.id == id).ok_or("The point selection is stale")? = point;
    validate_points(protocol, &result)?;
    Ok(result)
}

/// Appends imported rows with fresh IDs while preserving table order.
///
/// # Errors
/// Rejects invalid input, an invalid candidate table or capacity violations.
pub fn imported(points: &[PointDefinition], incoming: &[PointDefinition], protocol: &str) -> Result<Vec<PointDefinition>, String> {
    validate_count(points.len(), incoming.len())?;
    validate_points(protocol, incoming)?;
    let mut ids = points.iter().map(|p| p.id.clone()).collect();
    let mut result = points.to_vec();
    for point in incoming {
        let mut point = point.clone();
        point.id = unique_copy(&format!("imported-{}", point.id), "-", &mut ids);
        result.push(point);
    }
    validate_points(protocol, &result)?;
    Ok(result)
}

/// Validates a replacement table used by an explicitly confirmed reset.
///
/// # Errors
/// Rejects invalid defaults; runtime and scope admission belong to the caller.
pub fn reset(defaults: &[PointDefinition], protocol: &str) -> Result<Vec<PointDefinition>, String> {
    validate_points(protocol, defaults)?;
    Ok(defaults.to_vec())
}

/// Returns a fully validated replacement table without modifying the original.
///
/// # Errors
/// Rejects empty, stale or ambiguous selections and any invalid resulting row,
/// including unselected and disabled rows.
pub fn patched(
    points: &[PointDefinition],
    ids: &HashSet<String>,
    patch: &Patch,
    protocol: &str,
) -> Result<Vec<PointDefinition>, String> {
    validate_selection(points, ids)?;
    let mut result = points.to_vec();
    for point in &mut result {
        if ids.contains(&point.id) {
            if let Some(enabled) = patch.enabled {
                point.enabled = enabled;
            }
            if let Some(device_id) = &patch.device_id {
                point.device_id.clone_from(device_id);
            }
            if let Some(rule) = &patch.simulation {
                point.simulation.clone_from(rule);
            }
        }
    }
    validate_points(protocol, &result)?;
    Ok(result)
}

/// Appends disabled copies in source table order and returns their fresh IDs.
/// Addresses, values and rules are preserved without revalidating draft contents.
///
/// # Errors
/// Rejects empty, stale or ambiguous selections and tables exceeding the point limit.
pub fn duplicated(
    points: &[PointDefinition],
    ids: &HashSet<String>,
) -> Result<(Vec<PointDefinition>, HashSet<String>), String> {
    validate_selection(points, ids)?;
    validate_count(points.len(), ids.len())?;
    let mut used_ids = points.iter().map(|point| point.id.clone()).collect();
    let mut used_names = points.iter().map(|point| point.name.clone()).collect();
    let mut result = points.to_vec();
    let mut copied_ids = HashSet::new();
    for point in points.iter().filter(|point| ids.contains(&point.id)) {
        let mut copy = point.clone();
        copy.id = unique_copy(&format!("{}-copy", point.id.trim()), "-", &mut used_ids);
        let name = point.name.trim();
        let name = if name.is_empty() { "Data point" } else { name };
        copy.name = unique_copy(&format!("{name} copy"), " ", &mut used_names);
        copy.enabled = false;
        copied_ids.insert(copy.id.clone());
        result.push(copy);
    }
    Ok((result, copied_ids))
}

/// Removes only the explicitly selected IDs, allowing deletion of every row.
/// Draft contents are not revalidated, so invalid rows can still be removed.
///
/// # Errors
/// Rejects empty, stale or ambiguous selections without changing the original table.
pub fn deleted(
    points: &[PointDefinition],
    ids: &HashSet<String>,
) -> Result<Vec<PointDefinition>, String> {
    validate_selection(points, ids)?;
    Ok(points
        .iter()
        .filter(|point| !ids.contains(&point.id))
        .cloned()
        .collect())
}

fn validate_selection(points: &[PointDefinition], ids: &HashSet<String>) -> Result<(), String> {
    if ids.is_empty() {
        return Err("Select at least one simulator data point".into());
    }
    if ids.iter().any(|id| id.trim().is_empty()) {
        return Err("Selected simulator data point IDs cannot be empty".into());
    }
    let mut selected = HashSet::new();
    for point in points.iter().filter(|point| ids.contains(&point.id)) {
        if !selected.insert(point.id.as_str()) {
            return Err(format!(
                "Ambiguous selected simulator data point id: {}",
                point.id
            ));
        }
    }
    if selected.len() != ids.len() {
        return Err("The simulator data point selection is stale; select the points again".into());
    }
    Ok(())
}

fn unique_copy(base: &str, separator: &str, used: &mut HashSet<String>) -> String {
    let mut candidate = base.to_string();
    let mut suffix = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{base}{separator}{suffix}");
        suffix += 1;
    }
    candidate
}
