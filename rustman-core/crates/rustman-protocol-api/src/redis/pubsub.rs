//! Independent, non-durable PubSub lifecycle; no implicit key reads or publication.
use super::{RedisConfig, RedisError, RedisState, MAX_REDIS_KEY};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

pub const MAX_REDIS_PUSHES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RedisSubscriptionBinding {
    Exact(Vec<u8>),
    Pattern(Vec<u8>),
}

impl RedisSubscriptionBinding {
    pub fn validate(&self) -> Result<(), RedisError> {
        let bytes = match self {
            Self::Exact(bytes) | Self::Pattern(bytes) => bytes,
        };
        if bytes.len() > MAX_REDIS_KEY {
            return Err(RedisError::Invalid("Channel or pattern exceeds 1024 bytes"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedisPush {
    /// Process-local identity of the immutable subscription, never saved or reused.
    pub session_id: u64,
    pub channel: Vec<u8>,
    pub pattern: Option<Vec<u8>>,
    pub payload: Vec<u8>,
}

pub struct RedisSubscriptionConnection {
    pub session: Arc<dyn RedisSubscription>,
    pub messages: mpsc::Receiver<RedisPush>,
}

#[async_trait]
pub trait RedisSubscription: Send + Sync {
    fn id(&self) -> u64;
    fn state(&self) -> watch::Receiver<RedisState>;
    /// Wait for explicit removal acknowledgement, then close this connection.
    async fn unsubscribe(&self, cancellation: CancellationToken) -> Result<(), RedisError>;
    /// Close local ownership without claiming a broker acknowledgement.
    async fn close(&self) -> Result<(), RedisError>;
}

#[async_trait]
pub trait RedisSubscriber: Send + Sync {
    /// Redis PubSub crosses database boundaries; config's database is not isolation.
    async fn subscribe(
        &self,
        config: RedisConfig,
        binding: RedisSubscriptionBinding,
        cancellation: CancellationToken,
    ) -> Result<RedisSubscriptionConnection, RedisError>;
}
