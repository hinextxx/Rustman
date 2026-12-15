use crate::{SimulatorError, SimulatorKind};
use serde::{Deserialize, Serialize};

/// Validated service actions; TCP actions apply to read fragments, not messages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SocketResponseMode {
    Echo,
    Fixed,
    NoResponse,
    CloseAfterRead,
}

impl TryFrom<&str> for SocketResponseMode {
    type Error = SimulatorError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "echo" => Ok(Self::Echo),
            "fixed" => Ok(Self::Fixed),
            "no_response" => Ok(Self::NoResponse),
            "close_after_read" => Ok(Self::CloseAfterRead),
            _ => Err(SimulatorError::InvalidConfiguration(
                "Response mode must be echo, fixed, no_response or close_after_read".into(),
            )),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SocketServerConfig {
    pub tls: Option<crate::HttpServerTlsFiles>,
    pub response_mode: String,
    pub response_hex: String,
    pub delay_ms: u64,
    pub max_connections: usize,
}

impl Default for SocketServerConfig {
    fn default() -> Self {
        Self {
            tls: None,
            response_mode: "echo".into(),
            response_hex: "6f6b".into(),
            delay_ms: 0,
            max_connections: 32,
        }
    }
}

impl SocketServerConfig {
    pub fn mode(&self) -> Result<SocketResponseMode, SimulatorError> {
        self.response_mode.as_str().try_into()
    }

    pub fn validate_for(&self, kind: SimulatorKind) -> Result<(), SimulatorError> {
        self.validate()?;
        if kind == SimulatorKind::Udp && self.tls.is_some() {
            return Err(SimulatorError::InvalidConfiguration("TLS is TCP-only; UDP DTLS is not supported".into()));
        }
        if !matches!(kind, SimulatorKind::Tcp | SimulatorKind::Udp)
            || (kind == SimulatorKind::Udp && self.mode()? == SocketResponseMode::CloseAfterRead)
        {
            return Err(SimulatorError::InvalidConfiguration(
                "Close after read is TCP-only; UDP supports echo, fixed and no response".into(),
            ));
        }
        Ok(())
    }

    pub fn fixed_response(&self) -> Result<Vec<u8>, SimulatorError> {
        let compact: String = self
            .response_hex
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        if compact.len() > 65_507 * 2 {
            return Err(SimulatorError::InvalidConfiguration(
                "Fixed response exceeds 65507 bytes".into(),
            ));
        }
        hex::decode(compact).map_err(|_| {
            SimulatorError::InvalidConfiguration(
                "Fixed response must contain complete hexadecimal byte pairs".into(),
            )
        })
    }

    pub fn validate(&self) -> Result<(), SimulatorError> {
        if let Some(tls) = &self.tls { tls.validate()?; }
        self.mode()?;
        if self.delay_ms > 30_000 || !(1..=128).contains(&self.max_connections) {
            return Err(SimulatorError::InvalidConfiguration(
                "Delay must be 0-30000 ms and connection limit must be 1-128".into(),
            ));
        }
        self.fixed_response()?;
        Ok(())
    }
}
