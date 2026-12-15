//! Portable OPC UA monitoring definitions, independent of services and sessions.
use crate::monitor_definitions::{MonitorDraft, validate_monitor_drafts};
use rustman_iot_api::{MAX_MONITOR_GROUPS, OpcUaMonitorGroup};
use serde::{Deserialize, Serialize};

pub const MONITOR_DOCUMENT_KIND: &str = "rustman.opcua-monitor-group";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorNode {
    pub node_id: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorDocument {
    pub kind: String,
    pub version: u32,
    pub name: String,
    pub publishing_ms: u64,
    pub sampling_ms: u64,
    pub queue_size: u32,
    pub discard_oldest: bool,
    pub absolute_deadband: String,
    pub nodes: Vec<MonitorNode>,
}

impl MonitorDocument {
    pub fn from_draft(draft: &MonitorDraft) -> Self {
        let c = &draft.config;
        Self {
            kind: MONITOR_DOCUMENT_KIND.into(),
            version: 1,
            name: c.name.clone(),
            publishing_ms: c.publishing_ms,
            sampling_ms: c.sampling_ms,
            queue_size: c.queue_size,
            discard_oldest: c.discard_oldest,
            absolute_deadband: c.absolute_deadband.clone(),
            nodes: c
                .nodes
                .iter()
                .map(|n| MonitorNode {
                    node_id: n.clone(),
                    enabled: !draft.disabled.contains(n),
                })
                .collect(),
        }
    }

    fn draft(&self) -> MonitorDraft {
        MonitorDraft {
            config: OpcUaMonitorGroup {
                name: self.name.clone(),
                nodes: self.nodes.iter().map(|n| n.node_id.clone()).collect(),
                publishing_ms: self.publishing_ms,
                sampling_ms: self.sampling_ms,
                queue_size: self.queue_size,
                discard_oldest: self.discard_oldest,
                absolute_deadband: self.absolute_deadband.clone(),
            },
            disabled: self
                .nodes
                .iter()
                .filter(|n| !n.enabled)
                .map(|n| n.node_id.clone())
                .collect(),
        }
    }

    /// Validates structural policy. The unchanged adapter validates server Node IDs at use.
    /// # Errors
    /// Rejects foreign versions, empty/oversized groups, duplicate nodes and invalid parameters.
    pub fn validate(&self) -> Result<(), String> {
        if self.kind != MONITOR_DOCUMENT_KIND || self.version != 1 {
            return Err("Expected a current Rustman OPC UA monitoring group document".into());
        }
        self.draft().config.validate()
    }
}

/// Appends one inactive group; runtime subscription state is not part of this type.
/// # Errors
/// Rejects invalid or over-capacity imports before any existing definition changes.
pub fn import_monitor_group(
    existing: &[MonitorDraft],
    document: &MonitorDocument,
) -> Result<Vec<MonitorDraft>, String> {
    validate_monitor_drafts(existing)?;
    document.validate()?;
    if existing.len() >= MAX_MONITOR_GROUPS {
        return Err("At most four monitoring groups may be saved".into());
    }
    let mut draft = document.draft();
    if existing.iter().any(|d| d.config.name == draft.config.name) {
        for i in 2.. {
            let suffix = format!(" ({i})");
            let mut end = document.name.len().min(64 - suffix.len());
            while !document.name.is_char_boundary(end) {
                end -= 1;
            }
            let name = format!("{}{suffix}", &document.name[..end]);
            if existing.iter().all(|d| d.config.name != name) {
                draft.config.name = name;
                break;
            }
        }
    }
    let mut result = existing.to_vec();
    result.push(draft);
    validate_monitor_drafts(&result)?;
    Ok(result)
}

/// Appends definitions to one inactive group's candidate without mutating its settings.
/// # Errors
/// Rejects missing groups, empty batches, duplicates, invalid settings and capacity overflow.
pub fn append_monitor_nodes(
    existing: &[MonitorDraft],
    group: &str,
    nodes: &[MonitorNode],
) -> Result<Vec<MonitorDraft>, String> {
    validate_monitor_drafts(existing)?;
    if nodes.is_empty() {
        return Err("Paste contains no node definitions".into());
    }
    let index = existing.iter().position(|draft| draft.config.name == group)
        .ok_or("Select a monitoring group first")?;
    let mut document = MonitorDocument::from_draft(&existing[index]);
    document.nodes.extend_from_slice(nodes);
    document.validate()?;
    let mut result = existing.to_vec();
    result[index] = document.draft();
    validate_monitor_drafts(&result)?;
    Ok(result)
}
