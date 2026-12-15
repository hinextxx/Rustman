//! Atomic definition edits. No connection, subscription or persistence side effects.
use crate::monitor_definitions::{validate_monitor_drafts, MonitorDraft};
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub enum MonitorEdit {
    New,
    Duplicate(String),
    Delete(String),
    RemoveNodes {
        group: String,
        nodes: BTreeSet<String>,
    },
}

/// Returns validated replacement definitions without mutating the source.
/// # Errors
/// Rejects stale targets, invalid definitions and group capacity overflow.
pub fn apply(drafts: &[MonitorDraft], edit: &MonitorEdit) -> Result<Vec<MonitorDraft>, String> {
    validate_monitor_drafts(drafts)?;
    let mut result = drafts.to_vec();
    match edit {
        MonitorEdit::New | MonitorEdit::Duplicate(_) => {
            let mut draft = if let MonitorEdit::Duplicate(name) = edit {
                drafts
                    .iter()
                    .find(|d| d.config.name == *name)
                    .ok_or("Monitoring group no longer exists")?
                    .clone()
            } else {
                MonitorDraft::default()
            };
            draft.config.name = (1..=drafts.len() + 1)
                .map(|i| format!("Group {i}"))
                .find(|name| drafts.iter().all(|d| d.config.name != *name))
                .ok_or("No available monitoring group name")?;
            result.push(draft);
        }
        MonitorEdit::Delete(name) => {
            let index = result
                .iter()
                .position(|d| d.config.name == *name)
                .ok_or("Monitoring group no longer exists")?;
            result.remove(index);
        }
        MonitorEdit::RemoveNodes { group, nodes } => {
            let draft = result
                .iter_mut()
                .find(|d| d.config.name == *group)
                .ok_or("Monitoring group no longer exists")?;
            if nodes.is_empty() || nodes.iter().any(|n| !draft.config.nodes.contains(n)) {
                return Err("Select existing monitoring nodes before removal".into());
            }
            draft.config.nodes.retain(|n| !nodes.contains(n));
            draft.disabled.retain(|n| !nodes.contains(n));
        }
    }
    validate_monitor_drafts(&result)?;
    Ok(result)
}

/// Replaces one local `NodeId`, preserving its position and enabled state.
/// # Errors
/// Rejects stale targets and invalid replacement definitions without changing the source.
pub fn replace_node(
    drafts: &[MonitorDraft],
    group: &str,
    original: &str,
    replacement: &str,
) -> Result<Vec<MonitorDraft>, String> {
    validate_monitor_drafts(drafts)?;
    let mut result = drafts.to_vec();
    let draft = result
        .iter_mut()
        .find(|draft| draft.config.name == group)
        .ok_or("Monitoring group no longer exists")?;
    let node = draft
        .config
        .nodes
        .iter_mut()
        .find(|node| node.as_str() == original)
        .ok_or("Monitoring node no longer exists")?;
    *node = replacement.to_string();
    if draft.disabled.remove(original) {
        draft.disabled.insert(replacement.to_string());
    }
    validate_monitor_drafts(&result)?;
    Ok(result)
}
