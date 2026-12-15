//! Persist only IEC 104 connection definitions, never live values or session state.
use rustman_iot_api::{ConnectionOptions, Endpoint};
use serde::{Deserialize, Serialize};
mod state;
pub use state::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Iec104WorkspaceDraft {
    pub host: String,
    pub port: u16,
    pub common_address: u16,
    pub timeout_ms: u64,
}
impl Default for Iec104WorkspaceDraft {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 2404,
            common_address: 1,
            timeout_ms: 5000,
        }
    }
}
impl Iec104WorkspaceDraft {
    /// Validates the connection draft before opening a station connection.
    /// # Errors
    /// Rejects invalid addresses, ports, common addresses and timeout bounds.
    pub fn connection_options(&self) -> Result<ConnectionOptions, String> {
        self.host
            .parse::<std::net::Ipv4Addr>()
            .map_err(|_| "Use a station IPv4 address")?;
        if self.port == 0
            || !(1..=65534).contains(&self.common_address)
            || !(500..=30000).contains(&self.timeout_ms)
        {
            return Err(
                "Port 1..65535, common address 1..65534 and timeout 500..30000 ms are required"
                    .into(),
            );
        }
        let mut endpoint = Endpoint::new(&self.host, self.port);
        endpoint
            .options
            .insert("common_address".into(), self.common_address.to_string());
        Ok(ConnectionOptions::new(
            endpoint,
            std::time::Duration::from_millis(self.timeout_ms),
        ))
    }
}
