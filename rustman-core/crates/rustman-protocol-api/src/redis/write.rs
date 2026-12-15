//! Explicit one-key SET authority, independent of reads and publications.
use super::{MAX_REDIS_KEY, MAX_REDIS_REPLY_BYTES, RedisConfig, RedisError};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedisSetCondition {
    Always,
    IfAbsent,
    IfPresent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedisSetExpiry {
    Keep,
    Persistent,
    AfterMillis(u32),
}

#[derive(Clone)]
pub struct RedisSet {
    pub key: Vec<u8>,
    pub value: Vec<u8>,
    pub condition: RedisSetCondition,
    pub expiry: RedisSetExpiry,
}

impl RedisSet {
    pub fn validate(&self) -> Result<(), RedisError> {
        if self.key.len() > MAX_REDIS_KEY
            || self.key.len().saturating_add(self.value.len()) > MAX_REDIS_REPLY_BYTES
        {
            return Err(RedisError::Invalid(
                "SET requires a key up to 1024 bytes and at most 64 KiB combined key/value",
            ));
        }
        if self.expiry == RedisSetExpiry::AfterMillis(0) {
            return Err(RedisError::Invalid("SET expiry must be positive"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedisWriteUnconfirmed {
    Cancelled,
    Timeout,
    Transport,
    InvalidReply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedisWriteOutcome {
    /// Server acknowledgement only; not replication or durability evidence.
    Applied,
    ConditionNotMet,
    Rejected,
    Unconfirmed(RedisWriteUnconfirmed),
}

#[async_trait]
pub trait RedisWriter: Send + Sync {
    /// Errors precede possible SET admission; later failures are unconfirmed outcomes.
    /// Completion or future drop closes the owned driver/socket without retry.
    async fn set(
        &self,
        config: RedisConfig,
        command: RedisSet,
        cancellation: CancellationToken,
    ) -> Result<RedisWriteOutcome, RedisError>;
}
