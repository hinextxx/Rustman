use super::SnmpSession;
use async_trait::async_trait;
use rustman_iot_api::{
    snmp::{SnmpCommand, SnmpConnection},
    ConnectionOptions, OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};

pub struct SnmpConnector;

#[async_trait]
impl ProtocolConnector for SnmpConnector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::Snmp
    }
    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        let config = SnmpConnection::from_options(&options).map_err(RuntimeError::Connection)?;
        SnmpSession::connect(&config)
            .await
            .map(|session| Box::new(session) as Box<dyn ProtocolSession>)
            .map_err(RuntimeError::Connection)
    }
}

#[async_trait]
impl ProtocolSession for SnmpSession {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::Snmp
    }
    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        let command = SnmpCommand::from_request(&request).map_err(RuntimeError::Operation)?;
        let reply = self
            .execute(&command)
            .await
            .map_err(RuntimeError::Operation)?;
        Ok(OperationResponse {
            value: reply.value().map_err(RuntimeError::Operation)?,
            diagnostics: Vec::new(),
        })
    }
    async fn disconnect(&mut self) -> Result<()> {
        self.disconnect().await;
        Ok(())
    }
}
