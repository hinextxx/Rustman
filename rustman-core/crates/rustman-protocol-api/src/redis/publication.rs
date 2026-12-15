//! Deliberate one-shot publication, separate from read and subscription authority.
use super::{RedisConfig, RedisError, MAX_REDIS_KEY, MAX_REDIS_REPLY_BYTES};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct RedisPublication {
    pub channel: Vec<u8>,
    pub payload: Vec<u8>,
}

impl RedisPublication {
    pub fn validate(&self) -> Result<(), RedisError> {
        if self.channel.len() > MAX_REDIS_KEY
            || self.channel.len().saturating_add(self.payload.len()) > MAX_REDIS_REPLY_BYTES
        {
            return Err(RedisError::Invalid(
                "Publication requires a channel up to 1024 bytes and at most 64 KiB combined channel/payload",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedisPublishUnconfirmed {
    Cancelled,
    Timeout,
    Transport,
    InvalidReply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedisPublishOutcome {
    /// Receiver count only; neither durable delivery nor subscriber processing.
    Confirmed {
        receivers: u64,
    },
    Rejected,
    Unconfirmed(RedisPublishUnconfirmed),
}

#[async_trait]
pub trait RedisPublisher: Send + Sync {
    /// Errors precede possible command admission; later failures are unconfirmed outcomes.
    /// Every completion drops the local driver/socket. Dropping the future does the same.
    async fn publish(
        &self,
        config: RedisConfig,
        publication: RedisPublication,
        cancellation: CancellationToken,
    ) -> Result<RedisPublishOutcome, RedisError>;
}
