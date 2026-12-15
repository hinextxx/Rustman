//! Saved connection definitions and read-only admission; no protocol implementation.
use rustman_iot_api::{
    dlt645::{Dlt645Connection, Dlt645Read, Dlt645Transport},
    SerialParity, SerialSettings,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dlt645WorkspaceDraft {
    pub serial: bool,
    pub host: String,
    pub port: u16,
    pub serial_settings: SerialSettings,
    pub timeout_ms: u64,
    pub meter: String,
    pub identifier: String,
    pub poll_interval_ms: u64,
    pub read_list: Vec<Dlt645Read>,
}
impl Default for Dlt645WorkspaceDraft {
    fn default() -> Self {
        Self {
            serial: false,
            host: "127.0.0.1".into(),
            port: 8899,
            serial_settings: SerialSettings {
                device: String::new(),
                baud_rate: 2400,
                parity: SerialParity::Even,
                stop_bits: 1,
                virtual_port: false,
            },
            timeout_ms: 2000,
            meter: "000000000011".into(),
            identifier: "00010000".into(),
            poll_interval_ms: 1000,
            read_list: Vec::new(),
        }
    }
}
impl Dlt645WorkspaceDraft {
    /// # Errors
    /// Rejects invalid active transport configuration without discarding the inactive draft.
    pub fn connection(&self) -> Result<Dlt645Connection, String> {
        let config = Dlt645Connection {
            timeout_ms: self.timeout_ms,
            transport: if self.serial {
                Dlt645Transport::Serial {
                    settings: self.serial_settings.clone(),
                }
            } else {
                Dlt645Transport::Tcp {
                    host: self.host.clone(),
                    port: self.port,
                }
            },
        };
        config.validate()?;
        Ok(config)
    }
    /// # Errors
    /// Rejects invalid read targets or polling intervals.
    pub fn read(&self) -> Result<Dlt645Read, String> {
        validate_dlt645_read_list(&self.read_list)?;
        if !(500..=60_000).contains(&self.poll_interval_ms) {
            return Err("Polling interval must be 500..60000 ms".into());
        }
        if self.identifier.len() != 8 || !self.identifier.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Identifier must contain eight hexadecimal digits".into());
        }
        let read = Dlt645Read {
            meter: self.meter.clone(),
            identifier: u32::from_str_radix(&self.identifier, 16).map_err(|e| e.to_string())?,
        };
        read.validate()?;
        Ok(read)
    }
}

/// Validates saved read-only definitions without admitting live bus work.
///
/// # Errors
/// Rejects invalid, duplicate or excessive meter/identifier pairs.
pub fn validate_dlt645_read_list(targets: &[Dlt645Read]) -> Result<(), String> {
    if targets.len() > 32 { return Err("A meter read list supports at most 32 targets".into()); }
    let mut keys = std::collections::BTreeSet::new();
    for target in targets {
        target.validate()?;
        if !keys.insert((&target.meter, target.identifier)) {
            return Err("Duplicate meter/identifier pair in read list".into());
        }
    }
    Ok(())
}

/// Frozen, sequential work for one connection. Never persisted or automatically retried.
pub struct Dlt645ReadCycle { targets: Vec<Dlt645Read>, cursor: usize }
impl Dlt645ReadCycle {
    /// # Errors
    /// Rejects empty or invalid lists before any I/O.
    pub fn new(targets: Vec<Dlt645Read>) -> Result<Self, String> {
        validate_dlt645_read_list(&targets)?;
        if targets.is_empty() { return Err("Add a meter/identifier pair first".into()); }
        Ok(Self { targets, cursor: 0 })
    }
    #[must_use]
    pub fn current(&self) -> Option<&Dlt645Read> { self.targets.get(self.cursor) }
    /// # Errors
    /// Rejects mismatched responses rather than attributing them to a different row.
    pub fn accept(&mut self, reading: &rustman_iot_api::dlt645::Dlt645Reading) -> Result<(), String> {
        if !self.current().is_some_and(|target| target.meter == reading.meter && target.identifier == reading.identifier) {
            return Err("Meter response does not match the active list target; reconnect required".into());
        }
        self.cursor += 1;
        Ok(())
    }
}

#[derive(Default)]
pub struct Dlt645Activity {
    pub connected: bool,
    pub polling: bool,
    pending: Option<String>,
}
impl Dlt645Activity {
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
        self.pending = None;
        self.connected = false;
        self.polling = false;
    }
}
