use std::time::Duration;

use rustman_iot_api::{BackendFailureKind, ProtocolId};

pub const READ_RECOVERY_ATTEMPTS: u8 = 5;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum ReadRecoveryPhase {
    #[default]
    Idle,
    Waiting {
        delay_ms: u64,
    },
    Connecting,
    Recovered,
    Stopped,
    Exhausted,
}

#[derive(Clone, Debug, Default)]
pub struct ReadRecoveryStatus {
    pub attempts: u8,
    pub phase: ReadRecoveryPhase,
}

impl ReadRecoveryStatus {
    pub fn pending(&self) -> bool {
        matches!(
            self.phase,
            ReadRecoveryPhase::Waiting { .. } | ReadRecoveryPhase::Connecting
        )
    }
}

/// Per-run policy, not persisted. It cannot own or replay an operation or credential.
pub struct ReadRecovery {
    eligible: bool,
    status: ReadRecoveryStatus,
}

impl ReadRecovery {
    pub fn new(enabled: bool, repeat: bool, protocol: &ProtocolId) -> Self {
        Self {
            eligible: enabled && repeat && *protocol == ProtocolId::ModbusTcp,
            status: ReadRecoveryStatus::default(),
        }
    }

    pub fn status(&self) -> ReadRecoveryStatus {
        self.status.clone()
    }

    pub fn interrupted(&mut self, kind: Option<&BackendFailureKind>) -> Option<Duration> {
        if !self.eligible
            || !matches!(
                kind,
                Some(BackendFailureKind::TransientConnection | BackendFailureKind::Timeout)
            )
        {
            self.status.phase = ReadRecoveryPhase::Stopped;
            return None;
        }
        if self.status.attempts >= READ_RECOVERY_ATTEMPTS {
            self.status.phase = ReadRecoveryPhase::Exhausted;
            return None;
        }
        let delay_ms = 1000 << self.status.attempts;
        self.status.phase = ReadRecoveryPhase::Waiting { delay_ms };
        Some(Duration::from_millis(delay_ms))
    }

    pub fn begin_attempt(&mut self) -> bool {
        if !matches!(self.status.phase, ReadRecoveryPhase::Waiting { .. }) {
            return false;
        }
        self.status.attempts += 1;
        self.status.phase = ReadRecoveryPhase::Connecting;
        true
    }

    pub fn recovered(&mut self) {
        // A flapping connection does not replenish its finite retry budget.
        self.status.phase = ReadRecoveryPhase::Recovered;
    }
}
