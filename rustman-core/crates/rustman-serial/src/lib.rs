//! Shared serial framing; enabling transport adds the upstream asynchronous driver.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Parity {
    #[default]
    None,
    Even,
    Odd,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowControl {
    #[default]
    None,
    Software,
    Hardware,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SerialConfig {
    pub device: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: u8,
    pub flow_control: FlowControl,
    pub virtual_port: bool,
}
impl Default for SerialConfig {
    fn default() -> Self {
        Self {
            device: String::new(),
            baud_rate: 9600,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow_control: FlowControl::None,
            virtual_port: false,
        }
    }
}
impl SerialConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.device.trim().is_empty() || self.device.len() > 1024 || self.device.contains('\0') {
            return Err("A serial device path is required (at most 1024 bytes)".into());
        }
        if !(300..=4_000_000).contains(&self.baud_rate) {
            return Err("Baud rate must be between 300 and 4000000".into());
        }
        if !(5..=8).contains(&self.data_bits) || !(1..=2).contains(&self.stop_bits) {
            return Err("Serial framing requires 5-8 data bits and 1-2 stop bits".into());
        }
        if self.virtual_port
            && (self.data_bits != 8
                || self.parity != Parity::None
                || self.stop_bits != 1
                || self.flow_control != FlowControl::None)
        {
            return Err(
                "Virtual PTY mode requires 8 data bits, no parity, 1 stop bit and no flow control"
                    .into(),
            );
        }
        Ok(())
    }
}

#[cfg(feature = "transport")]
pub fn open(config: &SerialConfig) -> Result<tokio_serial::SerialStream, String> {
    use tokio_serial::{DataBits, SerialStream, StopBits};
    config.validate()?;
    if config.virtual_port {
        let path = std::fs::canonicalize(&config.device)
            .map_err(|e| format!("Cannot resolve virtual port: {e}"))?;
        let name = path.to_string_lossy();
        let pty = if cfg!(target_os = "macos") {
            name.strip_prefix("/dev/ttys")
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        } else if cfg!(target_os = "linux") {
            name.strip_prefix("/dev/pts/")
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        } else {
            false
        };
        if !pty {
            return Err(
                "Virtual mode accepts only a macOS/Linux PTY device; use native mode for hardware"
                    .into(),
            );
        }
    }
    // Upstream serialport skips IOSSIOSPEED only at baud zero. Never apply this
    // to hardware or silently retry failed physical settings as a virtual port.
    let baud = if config.virtual_port && cfg!(target_os = "macos") {
        0
    } else {
        config.baud_rate
    };
    let builder = tokio_serial::new(&config.device, baud)
        .data_bits(match config.data_bits {
            5 => DataBits::Five,
            6 => DataBits::Six,
            7 => DataBits::Seven,
            _ => DataBits::Eight,
        })
        .parity(match config.parity {
            Parity::None => tokio_serial::Parity::None,
            Parity::Even => tokio_serial::Parity::Even,
            Parity::Odd => tokio_serial::Parity::Odd,
        })
        .stop_bits(if config.stop_bits == 2 {
            StopBits::Two
        } else {
            StopBits::One
        })
        .flow_control(match config.flow_control {
            FlowControl::None => tokio_serial::FlowControl::None,
            FlowControl::Software => tokio_serial::FlowControl::Software,
            FlowControl::Hardware => tokio_serial::FlowControl::Hardware,
        });
    let stream = SerialStream::open(&builder)
        .map_err(|e| format!("Cannot open serial device {}: {e}", config.device))?;
    #[cfg(unix)]
    let stream = {
        let mut stream = stream;
        stream
            .set_exclusive(true)
            .map_err(|e| format!("Cannot own serial device exclusively: {e}"))?;
        stream
    };
    Ok(stream)
}

#[cfg(feature = "test-support")]
pub mod test_support;
