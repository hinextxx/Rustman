use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Serial framing is shared by the client and local simulator boundaries.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SerialSettings {
    #[serde(default)]
    pub virtual_port: bool,
    pub device: String,
    pub baud_rate: u32,
    pub parity: SerialParity,
    pub stop_bits: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SerialParity {
    None,
    Even,
    Odd,
}

impl SerialSettings {
    /// Parses the portable eight-data-bit, no-flow-control RTU configuration.
    ///
    /// # Errors
    /// Rejects missing devices and unsupported framing instead of guessing.
    pub fn from_options(options: &BTreeMap<String, String>) -> Result<Self, String> {
        let device = options.get("device").cloned().unwrap_or_default();
        if device.trim().is_empty() || device.len() > 1024 || device.contains('\0') {
            return Err("A serial device path is required (at most 1024 bytes)".into());
        }
        let baud_rate = options
            .get("baud_rate")
            .map_or("9600", String::as_str)
            .parse::<u32>()
            .map_err(|_| "Invalid baud rate")?;
        if !(300..=4_000_000).contains(&baud_rate) {
            return Err("Baud rate must be between 300 and 4000000".into());
        }
        let parity = match options.get("parity").map_or("Even", String::as_str) {
            "None" => SerialParity::None,
            "Even" => SerialParity::Even,
            "Odd" => SerialParity::Odd,
            _ => return Err("Parity must be None, Even or Odd".into()),
        };
        let stop_bits = match options.get("stop_bits").map_or("1", String::as_str) {
            "1" => 1,
            "2" => 2,
            _ => return Err("Stop bits must be 1 or 2".into()),
        };
        let virtual_port = match options.get("virtual_port").map_or("false", String::as_str) {
            "true" => true, "false" => false, _ => return Err("Virtual port must be true or false".into()),
        };
        if virtual_port && (parity != SerialParity::None || stop_bits != 1) {
            return Err("Virtual PTY requires parity None and one stop bit".into());
        }
        Ok(Self {
            virtual_port,
            device,
            baud_rate,
            parity,
            stop_bits,
        })
    }

    pub fn options(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("virtual_port".into(), self.virtual_port.to_string()),
            ("device".into(), self.device.clone()),
            ("baud_rate".into(), self.baud_rate.to_string()),
            ("parity".into(), format!("{:?}", self.parity)),
            ("stop_bits".into(), self.stop_bits.to_string()),
        ])
    }
}
