use serde::{Deserialize, Serialize};

use crate::ProtocolError;

pub const MAX_TCP_SEND_BYTES: usize = 1024 * 1024;
pub const MAX_UDP_DATAGRAM_BYTES: usize = 65_507;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TcpConnectionConfig {
    pub address: String,
    pub timeout_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UdpConnectionConfig {
    pub bind: std::net::SocketAddr,
    pub timeout_ms: u32,
}

pub fn validate_socket_address(address: &str) -> Result<(), ProtocolError> {
    let url = url::Url::parse(&format!("tcp://{address}")).map_err(|_| {
        ProtocolError::InvalidConfiguration("Expected host:port or [IPv6]:port".into())
    })?;
    if address.trim() != address
        || url.host_str().is_none_or(str::is_empty)
        || url.port().is_none_or(|port| port == 0)
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.path().is_empty()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ProtocolError::InvalidConfiguration(
            "Expected a remote host and port (1-65535), without a scheme or path".into(),
        ));
    }
    Ok(())
}

pub fn validate_socket_timeout(timeout_ms: u32) -> Result<(), ProtocolError> {
    if !(1..=300_000).contains(&timeout_ms) {
        return Err(ProtocolError::InvalidConfiguration(
            "Socket timeout must be between 1 and 300000 ms".into(),
        ));
    }
    Ok(())
}
