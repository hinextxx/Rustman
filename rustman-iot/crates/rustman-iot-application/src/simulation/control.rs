//! Selection preflight. The runtime still owns admission, fencing and write outcomes.
use std::collections::HashSet;

use rustman_iot_api::simulation::{
    SimulationAction, SimulationControl, SimulationRule, SimulationSnapshot,
};

use super::{scalar::Kind, Generator};
use crate::definitions::PointDefinition;

/// Prepare the complete explicit selection; never silently skip hidden or unavailable targets.
/// # Errors
/// Reject empty/duplicate/stale targets, incompatible states and restart-required snapshots.
pub fn prepare(
    snapshot: Option<&SimulationSnapshot>,
    definitions: &[PointDefinition],
    ids: &[String],
    action: SimulationAction,
) -> Result<SimulationControl, String> {
    let snapshot = snapshot.ok_or("Waiting for service snapshot")?;
    if snapshot.requires_restart {
        return Err("An update outcome is unknown; stop and restart the service".into());
    }
    if ids.is_empty() || ids.len() > 1024 {
        return Err("Select 1..1024 points".into());
    }
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(format!("{id}: duplicate target"));
        }
        let definition = definitions
            .iter()
            .find(|p| &p.id == id && p.enabled)
            .ok_or_else(|| format!("{id}: definition is missing or disabled"))?;
        let live = snapshot
            .points
            .iter()
            .find(|p| &p.point_id == id)
            .ok_or_else(|| format!("{id}: no active runtime point"))?;
        if !Generator::action_available(
            live.phase,
            definition.simulation != SimulationRule::Static,
            &action,
        ) {
            return Err(format!(
                "{}: action unavailable in {:?} state{}",
                definition.name,
                live.phase,
                if definition.simulation == SimulationRule::Static {
                    " (Static)"
                } else {
                    ""
                }
            ));
        }
        if let SimulationAction::SetValue { value } = &action {
            if let Some(kind) = Kind::from_name(&definition.data_type) {
                kind.validate(value)
                    .map_err(|e| format!("{}: {e}", definition.name))?;
            }
        }
    }
    Ok(SimulationControl {
        instance_id: snapshot.instance_id.clone(),
        revision: snapshot.revision,
        point_ids: ids.to_vec(),
        action,
    })
}
