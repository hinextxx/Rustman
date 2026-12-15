use crate::*;
use async_trait::async_trait;
use tokio::sync::mpsc;

#[async_trait]
pub trait ProtocolAdapter: Send {
    fn kind(&self) -> ProtocolKind;

    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError>;

    fn validate_operation(&self, _operation: &ProtocolOperation) -> Result<(), ProtocolError> {
        Ok(())
    }

    async fn connect(
        &mut self,
        session_id: SessionId,
        config: ProtocolConfig,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError>;

    async fn disconnect(
        &mut self,
        session_id: &SessionId,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError>;

    /// Own operation work until completion. Dropping this future must stop its child tasks.
    async fn execute(
        &mut self,
        session_id: &SessionId,
        operation: ProtocolOperation,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError>;

    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError>;
}
