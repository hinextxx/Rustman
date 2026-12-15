use rustman_iot_api::OpcUaMonitorGroup;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MonitorDraft {
    pub config: OpcUaMonitorGroup,
    pub disabled: BTreeSet<String>,
}

/// Validates saved definitions without creating a remote subscription.
/// # Errors
/// Rejects group capacity, duplicate names and invalid node or sampling parameters.
pub fn validate_monitor_drafts(drafts: &[MonitorDraft]) -> Result<(), String> {
    if drafts.len() > rustman_iot_api::MAX_MONITOR_GROUPS {
        return Err("At most four monitoring groups may be saved".into());
    }
    let mut names = BTreeSet::new();
    for draft in drafts {
        if !names.insert(&draft.config.name) {
            return Err("Duplicate monitoring group name".into());
        }
        if !draft
            .disabled
            .iter()
            .all(|node| draft.config.nodes.contains(node))
        {
            return Err("Disabled monitoring nodes must belong to the saved group".into());
        }
        let mut config = draft.config.clone();
        if config.nodes.is_empty() {
            config.nodes.push("i=84".into());
        }
        config.validate()?;
    }
    Ok(())
}
