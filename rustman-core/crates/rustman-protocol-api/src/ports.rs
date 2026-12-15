use async_trait::async_trait;

use crate::{ProtocolCommand, ProtocolConfig, ProtocolError, ProtocolEvent, ProtocolOperation};

/// Admission must be nonblocking. A rejected command must not begin execution.
#[async_trait]
pub trait ProtocolCommandPort: Send + Sync {
    /// Close admission and acknowledge adapter cleanup, independently of event delivery.
    async fn shutdown(&self) -> Result<(), ProtocolError> {
        Err(ProtocolError::RuntimeUnavailable)
    }
    fn send(&self, command: ProtocolCommand) -> Result<(), ProtocolError>;
    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError>;
    fn validate_operation(&self, operation: &ProtocolOperation) -> Result<(), ProtocolError>;
}

#[async_trait]
pub trait ProtocolEventSource: Send {
    async fn recv(&mut self) -> Option<ProtocolEvent>;
}
