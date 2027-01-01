//! Typed Redis commands and independent PubSub sessions.
pub mod publication;
pub mod pubsub;
mod security;
pub mod write;
pub(crate) use security::tls_origin;
pub use security::{validate_endpoint, RedisAuthentication, RedisConfig, RedisSecurity};
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub const MAX_REDIS_SESSIONS: usize = 16;
pub const MAX_REDIS_KEY: usize = 1024;
pub const MAX_REDIS_REPLY_BYTES: usize = 64 * 1024;
pub const MAX_REDIS_VALUES: usize = 256;
pub const MAX_REDIS_DEPTH: usize = 8;

#[derive(Clone, Debug)]
pub enum RedisRead {
    Ping,
    Type {
        key: Vec<u8>,
    },
    Get {
        key: Vec<u8>,
    },
    Strlen {
        key: Vec<u8>,
    },
    Ttl {
        key: Vec<u8>,
    },
    Scan {
        cursor: u64,
        pattern: Vec<u8>,
        count: u16,
    },
}

impl RedisRead {
    pub fn validate(&self) -> Result<(), RedisError> {
        let input = match self {
            Self::Ping => return Ok(()),
            Self::Type { key } | Self::Get { key } | Self::Strlen { key } | Self::Ttl { key } => {
                key
            }
            Self::Scan { pattern, count, .. } => {
                if !(1..=128).contains(count) {
                    return Err(RedisError::Invalid(
                        "SCAN COUNT must be 1-128; it is only a server hint",
                    ));
                }
                pattern
            }
        };
        if input.len() > MAX_REDIS_KEY {
            return Err(RedisError::Invalid(
                "Key or MATCH pattern exceeds 1024 bytes",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RedisValue {
    Nil,
    Integer(i64),
    Bytes(Vec<u8>),
    Simple(String),
    Array(Vec<RedisValue>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RedisReply {
    Value(RedisValue),
    /// COUNT is advisory. Duplicates and an empty non-terminal page are valid.
    ScanPage {
        cursor: u64,
        keys: Vec<Vec<u8>>,
    },
    ServerError {
        code: String,
        detail: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RedisError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("Redis operation queue or session capacity is full")]
    Busy,
    #[error("Redis connection closed; automatic reconnect and replay are disabled")]
    Closed,
    #[error("Redis operation cancelled; connection closed")]
    Cancelled,
    #[error("Redis deadline exceeded; connection closed")]
    Timeout,
    #[error("Redis transport or handshake failed")]
    Transport,
    #[error("Redis TLS handshake or certificate verification failed")]
    Tls,
    #[error("Redis authentication failed or credentials are required")]
    Authentication,
    #[error("Redis ACL denied this operation")]
    Authorization,
    #[error("Redis response exceeds retained size, count or nesting limits")]
    ReplyTooLarge,
    #[error("Redis PubSub message queue overflowed; subscription closed without replay")]
    PushOverflow,
    #[error("Redis returned an unsupported reply shape")]
    InvalidReply,
    #[error("Redis cleanup was not acknowledged")]
    CleanupUnconfirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RedisState {
    Connecting,
    Connected,
    Closed(Option<RedisError>),
}

#[async_trait]
pub trait RedisSession: Send + Sync {
    fn state(&self) -> watch::Receiver<RedisState>;
    async fn read(
        &self,
        command: RedisRead,
        cancellation: CancellationToken,
    ) -> Result<RedisReply, RedisError>;
    async fn close(&self) -> Result<(), RedisError>;
}

#[async_trait]
pub trait RedisConnector: Send + Sync {
    async fn connect(
        &self,
        config: RedisConfig,
        cancellation: CancellationToken,
    ) -> Result<Arc<dyn RedisSession>, RedisError>;
}
