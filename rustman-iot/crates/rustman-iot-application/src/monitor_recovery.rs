use std::{collections::BTreeMap, time::Duration};

use rustman_iot_api::{BackendFailureKind, OpcUaMonitorGroup, MAX_MONITOR_GROUPS};

pub const MONITOR_RECOVERY_ATTEMPTS: u8 = 5;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum MonitorRecoveryPhase {
    #[default]
    Idle,
    Waiting {
        delay_ms: u64,
    },
    Restoring,
    Recovered,
    Stopped,
    Exhausted,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MonitorRecoveryStatus {
    pub enabled: bool,
    pub attempts: u8,
    pub phase: MonitorRecoveryPhase,
    pub groups: Vec<String>,
}

/// Session-only read intent. It cannot contain a write, credential or live handle.
#[derive(Default)]
pub struct MonitorRecovery {
    status: MonitorRecoveryStatus,
    groups: BTreeMap<String, OpcUaMonitorGroup>,
}

impl MonitorRecovery {
    pub fn status(&self) -> MonitorRecoveryStatus {
        MonitorRecoveryStatus {
            groups: self.groups.keys().cloned().collect(),
            ..self.status.clone()
        }
    }

    pub fn pending(&self) -> bool {
        matches!(
            self.status.phase,
            MonitorRecoveryPhase::Waiting { .. } | MonitorRecoveryPhase::Restoring
        )
    }

    pub fn configure(&mut self, enabled: bool) {
        if enabled && !self.status.enabled {
            self.status.attempts = 0;
        }
        self.status.enabled = enabled;
        if !enabled {
            self.status.phase = MonitorRecoveryPhase::Stopped;
        }
    }

    /// Records only an acknowledged subscription definition.
    ///
    /// # Errors
    /// Rejects invalid or unbounded group definitions.
    pub fn record(&mut self, group: OpcUaMonitorGroup) -> Result<(), String> {
        group.validate()?;
        if !self.groups.contains_key(&group.name) && self.groups.len() >= MAX_MONITOR_GROUPS {
            return Err("At most four monitoring groups can be recovered".into());
        }
        self.groups.insert(group.name.clone(), group);
        Ok(())
    }

    pub fn forget(&mut self, name: &str) {
        self.groups.remove(name);
        if self.groups.is_empty() {
            self.status.phase = MonitorRecoveryPhase::Idle;
        }
    }

    pub fn definitions(&self) -> Vec<OpcUaMonitorGroup> {
        self.groups.values().cloned().collect()
    }

    /// Unknown, security/configuration and worker failures fail closed.
    pub fn interrupted(&mut self, kind: Option<&BackendFailureKind>) -> Option<Duration> {
        if !self.status.enabled
            || self.groups.is_empty()
            || kind != Some(&BackendFailureKind::TransientConnection)
        {
            self.status.phase = MonitorRecoveryPhase::Stopped;
            return None;
        }
        if self.status.attempts >= MONITOR_RECOVERY_ATTEMPTS {
            self.status.phase = MonitorRecoveryPhase::Exhausted;
            return None;
        }
        let delay_ms = 500 * (1_u64 << self.status.attempts);
        self.status.phase = MonitorRecoveryPhase::Waiting { delay_ms };
        Some(Duration::from_millis(delay_ms))
    }

    pub fn begin_attempt(&mut self) -> bool {
        if !matches!(self.status.phase, MonitorRecoveryPhase::Waiting { .. }) {
            return false;
        }
        self.status.attempts += 1;
        self.status.phase = MonitorRecoveryPhase::Restoring;
        true
    }

    pub fn recovered(&mut self) {
        // Do not reset the budget on flapping links. Only explicit user intent
        // or a new manual session can establish a fresh retry budget.
        self.status.phase = MonitorRecoveryPhase::Recovered;
    }

    pub fn reset_session(&mut self) {
        self.groups.clear();
        self.status.attempts = 0;
        self.status.phase = MonitorRecoveryPhase::Idle;
    }
}
