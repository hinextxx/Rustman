//! Shared authoring policy; wire validation remains in protocol adapters.
use rustman_iot_api::simulation::{SimulationCapabilities, SimulationRule, SimulationRuleKind};

pub const MODES: [&str; 6] = ["Static", "Ramp up", "Ramp down", "Toggle", "Sequence once", "Sequence loop"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RulePolicy {
    pub modes: [bool; 6],
    pub wrap: bool,
    pub minimum_interval_ms: u64,
    pub energy: bool,
}

impl RulePolicy {
    pub fn for_point(protocol: &str, data_type: &str, writable: bool) -> Self {
        let caps = SimulationCapabilities::for_protocol(protocol);
        let energy = protocol == "dlt645" && data_type == "float64";
        let supports = |kind| caps.as_ref().is_some_and(|c| c.types.iter().any(|t|
            t.data_type == data_type && t.rules.contains(&kind))) && (protocol != "bacnet" || writable);
        let ramp = supports(SimulationRuleKind::Ramp);
        let sequence = supports(SimulationRuleKind::Sequence);
        Self { modes: [true, ramp, ramp && !energy, supports(SimulationRuleKind::Toggle), sequence, sequence],
            wrap: ramp && !energy, minimum_interval_ms: caps.map_or(100, |c| c.minimum_interval_ms), energy }
    }

    pub fn intersect(&mut self, other: &Self) {
        for (allowed, next) in self.modes.iter_mut().zip(other.modes) { *allowed &= next; }
        self.wrap &= other.wrap;
        self.minimum_interval_ms = self.minimum_interval_ms.max(other.minimum_interval_ms);
        self.energy |= other.energy;
    }

    /// # Errors
    /// Rejects modes and boundary actions not qualified for the complete selection.
    pub fn validate(&self, rule: &SimulationRule) -> Result<(), String> {
        let mode = mode_index(rule);
        if !self.modes[mode] || matches!(rule, SimulationRule::Ramp { wrap: true, .. }) && !self.wrap {
            return Err("This generation mode or boundary is unavailable for the selected protocol/type/access; the draft is unchanged".into());
        }
        if rule.interval_ms().is_some_and(|ms| !(self.minimum_interval_ms..=60_000).contains(&ms)) {
            return Err(format!("Generation interval must be {}..60000 ms", self.minimum_interval_ms));
        }
        Ok(())
    }
}

pub fn mode_index(rule: &SimulationRule) -> usize {
    match rule {
        SimulationRule::Static => 0,
        SimulationRule::Ramp { decreasing: false, .. } => 1,
        SimulationRule::Ramp { decreasing: true, .. } => 2,
        SimulationRule::Toggle { .. } => 3,
        SimulationRule::Sequence { repeat: false, .. } => 4,
        SimulationRule::Sequence { repeat: true, .. } => 5,
    }
}
