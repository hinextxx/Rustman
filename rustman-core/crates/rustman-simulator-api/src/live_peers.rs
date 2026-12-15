//! Instance-scoped manual-event targets; peer identities are transient, not saved config.
use crate::{SimulatorError, SimulatorId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_LIVE_PEER_SELECTION: usize = 128;
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
pub enum LiveEventTarget {
    All,
    Selected { peer_ids: Vec<String> },
}
impl LiveEventTarget {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        if let Self::Selected { peer_ids } = self {
            let mut seen = HashSet::new();
            if peer_ids.is_empty()
                || peer_ids.len() > MAX_LIVE_PEER_SELECTION
                || peer_ids.iter().any(|id| {
                    id.is_empty()
                        || id.len() > 128
                        || id.chars().any(char::is_control)
                        || !seen.insert(id)
                })
            {
                return Err(SimulatorError::InvalidConfiguration(
                    "Select 1 to 128 distinct current peer identities".into(),
                ));
            }
        }
        Ok(())
    }
    pub fn includes(&self, id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Selected { peer_ids } => peer_ids.iter().any(|p| p == id),
        }
    }
    pub fn selected_count(&self) -> Option<usize> {
        match self {
            Self::All => None,
            Self::Selected { peer_ids } => Some(peer_ids.len()),
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LivePeerSnapshot {
    pub simulator_id: SimulatorId,
    pub peer_ids: Vec<String>,
    pub total: usize,
    pub limit: usize,
}
