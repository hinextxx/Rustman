//! Read-only captures of displayed acquisition state, not definitions or history.
pub mod comparison;

use std::collections::BTreeMap;

use rustman_iot_api::DataValue;
use serde::Serialize;

pub const MAX_CAPTURE_ROWS: usize = 128;
pub const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueScope {
    All,
    Filtered,
    Selected,
}

/// Numeric payloads use decimal strings so spreadsheet/JavaScript readers cannot
/// silently round 64-bit integers. Non-finite floats remain explicit strings.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum CapturedValue {
    Boolean(bool),
    Unsigned(String),
    Signed(String),
    Float(String),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<Self>),
    Object(BTreeMap<String, Self>),
    Null,
}

impl CapturedValue {
    /// # Errors
    /// Rejects oversized or excessively nested payloads before cloning them.
    pub fn capture(value: &DataValue, budget: &mut usize) -> Result<Self, String> {
        Self::bounded(value, budget, 0)
    }

    fn bounded(value: &DataValue, budget: &mut usize, depth: usize) -> Result<Self, String> {
        if depth > 32 {
            return Err("Acquired value nesting exceeds 32 levels".into());
        }
        charge(budget, 64)?;
        Ok(match value {
            DataValue::Boolean(v) => Self::Boolean(*v),
            DataValue::Unsigned(v) => Self::Unsigned(v.to_string()),
            DataValue::Signed(v) => Self::Signed(v.to_string()),
            DataValue::Float(v) => Self::Float(v.to_string()),
            DataValue::Text(v) => {
                charge(budget, v.len().saturating_mul(6))?;
                Self::Text(v.clone())
            }
            DataValue::Bytes(v) => {
                charge(budget, v.len().saturating_mul(4))?;
                Self::Bytes(v.clone())
            }
            DataValue::List(v) => Self::List(
                v.iter()
                    .map(|v| Self::bounded(v, budget, depth + 1))
                    .collect::<Result<_, _>>()?,
            ),
            DataValue::Object(v) => Self::Object(
                v.iter()
                    .map(|(key, v)| {
                        charge(budget, key.len().saturating_mul(6))?;
                        Ok((key.clone(), Self::bounded(v, budget, depth + 1)?))
                    })
                    .collect::<Result<_, String>>()?,
            ),
            DataValue::Null => Self::Null,
        })
    }
}

fn charge(budget: &mut usize, bytes: usize) -> Result<(), String> {
    *budget = budget
        .checked_sub(bytes)
        .ok_or("Acquired values exceed the 8 MiB export budget")?;
    Ok(())
}

#[derive(Clone, Serialize)]
pub struct AcquiredRow {
    pub id: String,
    pub name: String,
    pub target: String,
    pub unit: Option<u8>,
    pub data_type: String,
    pub enabled: bool,
    pub status: String,
    pub value: Option<CapturedValue>,
    pub raw: Option<CapturedValue>,
    pub received_unix_ms: Option<String>,
    pub source_timestamp: Option<String>,
    pub server_timestamp: Option<String>,
    #[serde(skip)]
    pub selected: bool,
    #[serde(skip)]
    pub visible: bool,
}

#[derive(Clone, Serialize)]
pub struct ValueCapture {
    pub schema: &'static str,
    pub captured_unix_ms: String,
    pub protocol: String,
    pub source: String,
    pub source_id: String,
    pub scope: ValueScope,
    pub total_count: usize,
    pub filtered_count: usize,
    pub selected_count: usize,
    pub hidden_selected_count: usize,
    pub rows: Vec<AcquiredRow>,
}

impl ValueCapture {
    /// # Errors
    /// Rejects empty or oversized captures. Callers must bound values while copying.
    pub fn new(
        protocol: String,
        source: String,
        source_id: String,
        captured_unix_ms: String,
        rows: Vec<AcquiredRow>,
    ) -> Result<Self, String> {
        if rows.is_empty() || rows.len() > MAX_CAPTURE_ROWS {
            return Err(
                "Select a nonempty point list or monitoring group (at most 128 rows)".into(),
            );
        }
        Ok(Self {
            schema: "rustman.acquired-values.v1",
            captured_unix_ms,
            protocol,
            source,
            source_id,
            scope: ValueScope::All,
            total_count: rows.len(),
            filtered_count: rows.iter().filter(|r| r.visible).count(),
            selected_count: rows.iter().filter(|r| r.selected).count(),
            hidden_selected_count: rows.iter().filter(|r| r.selected && !r.visible).count(),
            rows,
        })
    }

    /// # Errors
    /// Rejects empty scope selections; never performs network operations.
    pub fn select(mut self, scope: ValueScope) -> Result<Self, String> {
        self.scope = scope;
        self.rows.retain(|row| match scope {
            ValueScope::All => true,
            ValueScope::Filtered => row.visible,
            ValueScope::Selected => row.selected,
        });
        if self.rows.is_empty() {
            return Err("The captured export scope contains no rows".into());
        }
        Ok(self)
    }
}
