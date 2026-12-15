//! Inactive SNMP definitions and read lifecycle; transport and credentials stay outside storage.
use rustman_iot_api::snmp::{SnmpCommand, SnmpConnection};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnmpReadMode {
    #[default]
    Get,
    GetNext,
    GetBulk,
    Walk,
}
impl SnmpReadMode {
    pub const ALL: [Self; 4] = [Self::Get, Self::GetNext, Self::GetBulk, Self::Walk];
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::GetNext => "GETNEXT",
            Self::GetBulk => "GETBULK",
            Self::Walk => "Walk",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SnmpWorkspaceDraft {
    pub host: String,
    pub port: u16,
    pub timeout_ms: u64,
    pub mode: SnmpReadMode,
    pub oids: String,
    pub repetitions: u16,
    pub rows: u16,
    pub pages: u16,
    pub poll_interval_ms: u64,
}
impl Default for SnmpWorkspaceDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 161,
            timeout_ms: 3000,
            mode: SnmpReadMode::Get,
            oids: "1.3.6.1.2.1.1.1.0".into(),
            repetitions: 8,
            rows: 128,
            pages: 16,
            poll_interval_ms: 1000,
        }
    }
}
impl SnmpWorkspaceDraft {
    #[must_use]
    pub fn is_default(&self) -> bool { self == &Self::default() }

    /// # Errors
    /// Rejects invalid saved definitions without needing or retaining credentials.
    pub fn validate(&self) -> Result<(), String> {
        self.connection("validation-only".into())?;
        if !(500..=60_000).contains(&self.poll_interval_ms)
            || !(1..=16).contains(&self.repetitions)
            || !(1..=512).contains(&self.rows)
            || !(1..=64).contains(&self.pages)
        {
            return Err("Poll interval 500..60000 ms, repetitions 1..16, rows 1..512 and pages 1..64 required".into());
        }
        self.command()?;
        Ok(())
    }
    /// # Errors
    /// Requires an explicit credential for a live connection; never persists it.
    pub fn connection(&self, community: String) -> Result<SnmpConnection, String> {
        let config = SnmpConnection {
            host: self.host.clone(),
            port: self.port,
            timeout_ms: self.timeout_ms,
            community,
        };
        config.validate()?;
        Ok(config)
    }
    /// # Errors
    /// Rejects unbounded targets and multiple roots for a subtree walk.
    pub fn command(&self) -> Result<SnmpCommand, String> {
        if self.oids.len() > 16 * 1025 {
            return Err("OID definition exceeds 16 KiB".into());
        }
        let oids = self
            .oids
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        let command = match self.mode {
            SnmpReadMode::Get => SnmpCommand::Get { oids },
            SnmpReadMode::GetNext => SnmpCommand::GetNext { oids },
            SnmpReadMode::GetBulk => SnmpCommand::GetBulk {
                oids,
                repetitions: self.repetitions,
            },
            SnmpReadMode::Walk => {
                if oids.len() != 1 {
                    return Err("Walk requires exactly one numeric subtree root".into());
                }
                SnmpCommand::Walk {
                    root: oids[0].clone(),
                    rows: self.rows,
                    pages: self.pages,
                }
            }
        };
        command.validate()?;
        Ok(command)
    }
}

/// Runtime-only, single-flight generation fence. Never serialized or restored.
#[derive(Default)]
pub struct SnmpActivity {
    pub connected: bool,
    pub polling: bool,
    pending: Option<String>,
}
impl SnmpActivity {
    #[must_use]
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn begin(&mut self, id: String) -> bool {
        if self.pending() {
            return false;
        }
        self.pending = Some(id);
        true
    }
    pub fn finish(&mut self, id: &str, connected: bool) -> bool {
        if self.pending.as_deref() != Some(id) {
            return false;
        }
        self.pending = None;
        self.connected = connected;
        if !connected {
            self.polling = false;
        }
        true
    }
    pub fn stop(&mut self) {
        *self = Self::default();
    }
}
