//! Read-only commands and independent PubSub; no raw commands or live persistence.
pub mod publication;
pub mod pubsub;
pub mod write;
use std::{net::SocketAddr, sync::Arc};

use async_trait::async_trait;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub const MAX_REDIS_SESSIONS: usize = 16;
pub const MAX_REDIS_KEY: usize = 1024;
pub const MAX_REDIS_REPLY_BYTES: usize = 64 * 1024;
pub const MAX_REDIS_VALUES: usize = 256;
pub const MAX_REDIS_DEPTH: usize = 8;

#[derive(Clone, Debug)]
pub struct RedisConfig {
    pub endpoint: String,
    pub timeout_ms: u32,
}

impl RedisConfig {
    pub fn address(&self) -> Result<SocketAddr, RedisError> {
        if self.endpoint.len() > 2048
            || self
                .endpoint
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || !(100..=30_000).contains(&self.timeout_ms)
        {
            return Err(RedisError::Invalid("Invalid Redis endpoint or timeout"));
        }
        let url = url::Url::parse(&self.endpoint)
            .map_err(|_| RedisError::Invalid("Invalid Redis endpoint"))?;
        let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
        let ip = host
            .parse()
            .map_err(|_| RedisError::Invalid("Use a literal IP address"))?;
        let database = url.path().strip_prefix('/').unwrap_or("");
        if url.scheme() != "redis"
            || url.port().is_none_or(|port| port == 0)
            || !url.username().is_empty()
            || url.password().is_some()
            || database.is_empty()
            || !database.bytes().all(|c| c.is_ascii_digit())
            || !database.parse::<u8>().is_ok_and(|db| db <= 15)
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(RedisError::Invalid("Experimental Redis requires redis://IP:port/db (0-15); credentials, DNS and TLS are not enabled"));
        }
        Ok(SocketAddr::new(ip, url.port().expect("validated port")))
    }
}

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
