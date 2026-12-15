use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{DataValue, OperationKind, OperationRequest};

pub const MAX_MONITOR_GROUPS: usize = 4;
pub const MAX_MONITOR_POINTS: usize = 64;

/// Saved monitoring intent, never a remote subscription or live session handle.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpcUaMonitorGroup {
    pub name: String,
    pub nodes: Vec<String>,
    pub publishing_ms: u64,
    pub sampling_ms: u64,
    pub queue_size: u32,
    pub discard_oldest: bool,
    pub absolute_deadband: String,
}

impl Default for OpcUaMonitorGroup {
    fn default() -> Self {
        Self {
            name: "Default".into(),
            nodes: Vec::new(),
            publishing_ms: 250,
            sampling_ms: 250,
            queue_size: 1,
            discard_oldest: true,
            absolute_deadband: String::new(),
        }
    }
}

impl OpcUaMonitorGroup {
    /// Checks the bounded, protocol-independent monitoring parameters.
    ///
    /// # Errors
    /// Returns an error for invalid names, node lists, intervals or queue limits.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.len() > 64 {
            return Err("Group name must contain 1-64 bytes".into());
        }
        if self.nodes.is_empty() || self.nodes.len() > MAX_MONITOR_POINTS {
            return Err("A monitoring group requires 1-64 nodes".into());
        }
        if self
            .nodes
            .iter()
            .any(|n| n.trim().is_empty() || n.len() > 512)
        {
            return Err("Node IDs must contain 1-512 bytes".into());
        }
        if self.nodes.iter().collect::<BTreeSet<_>>().len() != self.nodes.len() {
            return Err("Duplicate node IDs are not allowed in one group".into());
        }
        if !(100..=60_000).contains(&self.publishing_ms)
            || !(100..=60_000).contains(&self.sampling_ms)
            || !(1..=32).contains(&self.queue_size)
        {
            return Err("Intervals must be 100-60000 ms and queue size 1-32".into());
        }
        if !self.absolute_deadband.is_empty() {
            let value = self
                .absolute_deadband
                .parse::<f64>()
                .map_err(|_| "Absolute deadband must be a number")?;
            if !value.is_finite() || value < 0.0 || self.absolute_deadband.len() > 64 {
                return Err("Absolute deadband must be finite and nonnegative".into());
            }
        }
        Ok(())
    }

    pub fn request(&self, operation: OperationKind) -> OperationRequest {
        OperationRequest {
            operation,
            target: String::new(),
            quantity: None,
            value: None,
            options: BTreeMap::from([
                ("group".into(), DataValue::Text(self.name.clone())),
                (
                    "absolute_deadband".into(),
                    DataValue::Text(self.absolute_deadband.clone()),
                ),
                (
                    "nodes".into(),
                    DataValue::List(self.nodes.iter().cloned().map(DataValue::Text).collect()),
                ),
                (
                    "publishing_ms".into(),
                    DataValue::Unsigned(self.publishing_ms),
                ),
                ("sampling_ms".into(), DataValue::Unsigned(self.sampling_ms)),
                (
                    "queue_size".into(),
                    DataValue::Unsigned(u64::from(self.queue_size)),
                ),
                (
                    "discard_oldest".into(),
                    DataValue::Boolean(self.discard_oldest),
                ),
            ]),
        }
    }

    /// Decodes and validates saved monitoring intent at the daemon boundary.
    ///
    /// # Errors
    /// Returns an error for malformed or out-of-range configuration values.
    pub fn from_request(request: &OperationRequest) -> Result<Self, String> {
        let number = |key: &str, default| match request.options.get(key) {
            None => Ok(default),
            Some(DataValue::Unsigned(value)) => Ok(*value),
            _ => Err(format!("{key} must be an unsigned integer")),
        };
        let nodes = match request.options.get("nodes") {
            Some(DataValue::List(nodes)) => nodes
                .iter()
                .map(|n| match n {
                    DataValue::Text(n) => Ok(n.clone()),
                    _ => Err("Node IDs must be strings".into()),
                })
                .collect::<Result<Vec<_>, String>>()?,
            None => vec![request.target.clone()],
            _ => return Err("nodes must be a list".into()),
        };
        let interval = number("interval_ms", 250)?;
        let group = Self {
            name: monitor_group_name(request)?,
            absolute_deadband: match request.options.get("absolute_deadband") {
                None => String::new(),
                Some(DataValue::Text(value)) => value.clone(),
                _ => return Err("Absolute deadband must be text".into()),
            },
            nodes,
            publishing_ms: number("publishing_ms", interval)?,
            sampling_ms: number("sampling_ms", interval)?,
            queue_size: u32::try_from(number("queue_size", 1)?)
                .map_err(|_| "Queue size is too large")?,
            discard_oldest: match request.options.get("discard_oldest") {
                None => true,
                Some(DataValue::Boolean(value)) => *value,
                _ => return Err("discard_oldest must be a boolean".into()),
            },
        };
        group.validate()?;
        Ok(group)
    }
}

/// Resolves a bounded local group name, not a server subscription identifier.
///
/// # Errors
/// Returns an error when the provided name is empty, oversized or not text.
pub fn monitor_group_name(request: &OperationRequest) -> Result<String, String> {
    match request.options.get("group") {
        None => Ok("Default".into()),
        Some(DataValue::Text(name)) if !name.trim().is_empty() && name.len() <= 64 => {
            Ok(name.clone())
        }
        _ => Err("Group name must contain 1-64 bytes".into()),
    }
}
