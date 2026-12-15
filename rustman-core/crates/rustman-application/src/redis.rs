//! Redis read policy and independently owned subscription lifecycles.
mod owner;
mod one_shot;
mod write;
pub use write::{RedisWriteObservation, RedisWriteReview, RedisWriteScope, RedisWriteService};
pub use owner::{ReadObservation, RedisClient, RedisScanContinuation, RedisService};
mod pubsub;
pub use pubsub::{
    prepare_subscription, RedisPubSubService, RedisSubscriptionClient, RedisSubscriptionInbox,
};
mod publication;
pub use publication::{
    prepare_publication, PreparedRedisPublication, RedisPublishObservation, RedisPublishScope,
    RedisPublishService,
};
mod services;
pub use services::RedisServices;

use crate::{environment::TemplateContext, sockets::SocketEncodingExt};
use rustman_domain::request::{RedisDefinition, RedisOperation, SocketEncoding};
use rustman_protocol_api::redis::*;

pub fn prepare_connection(
    input: &RedisDefinition,
    context: &TemplateContext,
) -> Result<RedisConfig, String> {
    input.validate_for_save()?;
    let config = RedisConfig {
        endpoint: context
            .resolve(&input.endpoint)
            .map_err(|e| e.to_string())?,
        timeout_ms: context
            .resolve(&input.timeout_ms)
            .map_err(|e| e.to_string())?
            .parse()
            .map_err(|_| "Timeout must be whole milliseconds")?,
    };
    config.address().map_err(|e| e.to_string())?;
    Ok(config)
}

/// A deliberate Execute always starts SCAN at zero; continuation is runtime-owned.
pub fn prepare_read(
    input: &RedisDefinition,
    context: &TemplateContext,
) -> Result<RedisRead, String> {
    input.validate_for_save()?;
    let decode = |encoding: SocketEncoding, value: &str| {
        let value = context.resolve(value).map_err(|e| e.to_string())?;
        if value.len() > 4096 {
            return Err("Resolved Redis key input exceeds 4096 bytes".into());
        }
        encoding.decode(&value).map_err(|e| e.to_string())
    };
    let command = match input.operation {
        RedisOperation::Ping => RedisRead::Ping,
        RedisOperation::Type => RedisRead::Type {
            key: decode(input.key_encoding, &input.key)?,
        },
        RedisOperation::Get => RedisRead::Get {
            key: decode(input.key_encoding, &input.key)?,
        },
        RedisOperation::Strlen => RedisRead::Strlen {
            key: decode(input.key_encoding, &input.key)?,
        },
        RedisOperation::Ttl => RedisRead::Ttl {
            key: decode(input.key_encoding, &input.key)?,
        },
        RedisOperation::Scan => RedisRead::Scan {
            cursor: 0,
            pattern: decode(input.pattern_encoding, &input.pattern)?,
            count: context
                .resolve(&input.scan_count)
                .map_err(|e| e.to_string())?
                .parse()
                .map_err(|_| "SCAN COUNT must be a whole number")?,
        },
    };
    command.validate().map_err(|e| e.to_string())?;
    Ok(command)
}
