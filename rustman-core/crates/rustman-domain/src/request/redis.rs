//! Saved Redis authoring; cursors, subscription identities and connections are never saved.
use super::{PayloadEncoding, SocketEncoding};
use serde::{Deserialize, Serialize};

pub const MAX_REDIS_PUBLICATION_INPUT: usize = 192 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RedisOperation {
    #[default]
    Ping,
    Type,
    Get,
    Strlen,
    Ttl,
    Scan,
}

impl RedisOperation {
    pub const ALL: [Self; 6] = [
        Self::Ping,
        Self::Type,
        Self::Get,
        Self::Strlen,
        Self::Ttl,
        Self::Scan,
    ];
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ping => "PING",
            Self::Type => "TYPE",
            Self::Get => "GET",
            Self::Strlen => "STRLEN",
            Self::Ttl => "TTL",
            Self::Scan => "SCAN",
        }
    }
    pub fn from_label(label: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.label() == label)
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedisDefinition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<super::RedisSecuritySelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pubsub: Option<RedisPubSubDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication: Option<RedisPublicationDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write: Option<RedisWriteDefinition>,
    #[serde(with = "super::redis_security::endpoint")]
    pub endpoint: String,
    pub timeout_ms: String,
    pub operation: RedisOperation,
    pub key: String,
    pub key_encoding: SocketEncoding,
    pub pattern: String,
    pub pattern_encoding: SocketEncoding,
    pub scan_count: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RedisSubscriptionMode {
    #[default]
    Exact,
    Pattern,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedisPubSubDefinition {
    pub mode: RedisSubscriptionMode,
    pub channel: String,
    pub encoding: SocketEncoding,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedisPublicationDefinition {
    pub channel: String,
    pub channel_encoding: SocketEncoding,
    pub payload: String,
    pub payload_encoding: PayloadEncoding,
}

impl Default for RedisPublicationDefinition {
    fn default() -> Self {
        Self {
            channel: String::new(),
            channel_encoding: SocketEncoding::Text,
            payload: String::new(),
            payload_encoding: PayloadEncoding::Text,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RedisWriteCondition {
    Always,
    #[default]
    IfAbsent,
    IfPresent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RedisWriteExpiry {
    #[default]
    Keep,
    Persistent,
    AfterMillis,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedisWriteDefinition {
    pub key: String,
    pub key_encoding: SocketEncoding,
    pub value: String,
    pub value_encoding: PayloadEncoding,
    pub condition: RedisWriteCondition,
    pub expiry: RedisWriteExpiry,
    pub expiry_ms: String,
}

impl Default for RedisWriteDefinition {
    fn default() -> Self {
        Self {
            key: String::new(),
            key_encoding: SocketEncoding::Text,
            value: String::new(),
            value_encoding: PayloadEncoding::Text,
            condition: RedisWriteCondition::IfAbsent,
            expiry: RedisWriteExpiry::Keep,
            expiry_ms: "60000".into(),
        }
    }
}

impl std::fmt::Debug for RedisDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisDefinition").finish_non_exhaustive()
    }
}

impl Default for RedisDefinition {
    fn default() -> Self {
        Self {
            security: None,
            pubsub: None,
            publication: None,
            write: None,
            endpoint: String::new(),
            timeout_ms: "2000".into(),
            operation: RedisOperation::Ping,
            key: String::new(),
            key_encoding: SocketEncoding::Text,
            pattern: "*".into(),
            pattern_encoding: SocketEncoding::Text,
            scan_count: "32".into(),
        }
    }
}

impl RedisDefinition {
    pub fn endpoint_unavailable(&self) -> bool {
        self.endpoint == super::redis_security::endpoint::UNAVAILABLE
    }

    pub fn validate_for_save(&self) -> Result<(), &'static str> {
        super::redis_security::endpoint::validate(&self.endpoint)?;
        self.validate_for_open()
    }

    pub(super) fn validate_for_open(&self) -> Result<(), &'static str> {
        if self.security.is_some() || !self.endpoint_unavailable() {
            super::redis_security::endpoint::validate(&self.endpoint)?;
        }
        if let Some(security) = &self.security {
            security.validate_for_save()?;
        }
        if self.write.as_ref().is_some_and(|write| {
            write.key.len() > 4096
                || write.value.len() > MAX_REDIS_PUBLICATION_INPUT
                || write.expiry_ms.len() > 64
        }) {
            return Err("Redis write draft exceeds key, value or expiry input limits");
        }
        if self.publication.as_ref().is_some_and(|publication| {
            publication.channel.len() > 4096
                || publication.payload.len() > MAX_REDIS_PUBLICATION_INPUT
        }) {
            return Err("Redis publication draft exceeds channel or payload input limits");
        }
        if self
            .pubsub
            .as_ref()
            .is_some_and(|pubsub| pubsub.channel.len() > 4096)
        {
            return Err("Redis subscription draft exceeds 4096 bytes");
        }
        if self.timeout_ms.len() > 64
            || self.scan_count.len() > 64
            || self.key.len() > 4096
            || self.pattern.len() > 4096
        {
            return Err("Redis draft exceeds endpoint, numeric or key input limits");
        }
        Ok(())
    }
}
