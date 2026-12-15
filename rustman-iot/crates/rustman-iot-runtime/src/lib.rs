use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use rustman_iot_api::{
    ConnectionOptions, OperationRequest, OperationResponse, ProtocolId, SessionId,
};
use thiserror::Error;
use tokio::sync::{Mutex, RwLock};

type SharedSession = Arc<Mutex<Box<dyn ProtocolSession>>>;

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("transient connection failure: {0}")]
    TransientConnection(String),
    #[error("protocol {0} is not registered")]
    ProtocolUnavailable(ProtocolId),
    #[error("session {0} does not exist")]
    SessionUnavailable(SessionId),
    #[error("connection failed: {0}")]
    Connection(String),
    #[error("operation failed: {0}")]
    Operation(String),
    #[error("operation timed out")]
    Timeout,
}

pub type Result<T> = std::result::Result<T, RuntimeError>;

#[async_trait]
pub trait ProtocolSession: Send {
    fn protocol(&self) -> ProtocolId;

    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse>;

    async fn disconnect(&mut self) -> Result<()> {
        Ok(())
    }
}

#[async_trait]
pub trait ProtocolConnector: Send + Sync {
    fn protocol(&self) -> ProtocolId;

    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>>;
}

#[derive(Default)]
pub struct ProtocolRegistry {
    connectors: RwLock<HashMap<ProtocolId, Arc<dyn ProtocolConnector>>>,
}

impl ProtocolRegistry {
    /// Registers or replaces the connector for its protocol.
    pub async fn register(&self, connector: Arc<dyn ProtocolConnector>) {
        self.connectors
            .write()
            .await
            .insert(connector.protocol(), connector);
    }

    /// Returns all registered protocols in stable display order.
    pub async fn registered_protocols(&self) -> Vec<ProtocolId> {
        let mut protocols = self
            .connectors
            .read()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        protocols.sort_by_key(ToString::to_string);
        protocols
    }

    /// Returns the connector registered for a protocol.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::ProtocolUnavailable`] when no connector is registered.
    pub async fn connector(&self, protocol: &ProtocolId) -> Result<Arc<dyn ProtocolConnector>> {
        self.connectors
            .read()
            .await
            .get(protocol)
            .cloned()
            .ok_or_else(|| RuntimeError::ProtocolUnavailable(protocol.clone()))
    }
}

#[derive(Default)]
pub struct SessionRuntime {
    registry: ProtocolRegistry,
    sessions: RwLock<HashMap<SessionId, SharedSession>>,
    next_session_id: std::sync::atomic::AtomicU64,
}

impl SessionRuntime {
    /// Returns the connector registry used by this runtime.
    pub fn registry(&self) -> &ProtocolRegistry {
        &self.registry
    }

    /// Opens and stores a protocol session.
    ///
    /// # Errors
    ///
    /// Returns an error when the protocol is unavailable or its connector cannot connect.
    pub async fn connect(
        &self,
        protocol: ProtocolId,
        options: ConnectionOptions,
    ) -> Result<SessionId> {
        let connector = self.registry.connector(&protocol).await?;
        let session = connector.connect(options).await?;
        let sequence = self
            .next_session_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SessionId::new(format!("session-{sequence}"));
        self.sessions
            .write()
            .await
            .insert(id.clone(), Arc::new(Mutex::new(session)));
        Ok(id)
    }

    /// Executes one operation against an open session.
    ///
    /// # Errors
    ///
    /// Returns an error when the session is unavailable or the protocol operation fails.
    pub async fn execute(
        &self,
        session_id: &SessionId,
        request: OperationRequest,
    ) -> Result<OperationResponse> {
        let session = self
            .sessions
            .read()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| RuntimeError::SessionUnavailable(session_id.clone()))?;
        let result = session.lock().await.execute(request).await;
        result
    }

    /// Removes and gracefully disconnects a session.
    ///
    /// # Errors
    ///
    /// Returns an error when the session does not exist or disconnection fails.
    pub async fn disconnect(&self, session_id: &SessionId) -> Result<()> {
        let session = self
            .sessions
            .write()
            .await
            .remove(session_id)
            .ok_or_else(|| RuntimeError::SessionUnavailable(session_id.clone()))?;
        let result = session.lock().await.disconnect().await;
        result
    }
}
