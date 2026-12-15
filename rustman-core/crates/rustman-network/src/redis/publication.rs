//! One explicit PUBLISH; private transport ownership is shared, execution authority is not.
use super::one_shot::{self, Outcome, Unconfirmed};
use async_trait::async_trait;
use redis::Value;
use rustman_protocol_api::redis::{RedisConfig, RedisError, publication::*};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct RedisPublishAdapter;

#[async_trait]
impl RedisPublisher for RedisPublishAdapter {
    async fn publish(
        &self,
        config: RedisConfig,
        publication: RedisPublication,
        cancellation: CancellationToken,
    ) -> Result<RedisPublishOutcome, RedisError> {
        publication.validate()?;
        let mut command = redis::cmd("PUBLISH");
        command.arg(publication.channel).arg(publication.payload);
        Ok(
            match one_shot::execute(config, command, cancellation).await? {
                Outcome::Reply(Value::Int(count)) if count >= 0 => RedisPublishOutcome::Confirmed {
                    receivers: count as u64,
                },
                Outcome::Reply(_) => {
                    RedisPublishOutcome::Unconfirmed(RedisPublishUnconfirmed::InvalidReply)
                }
                Outcome::Rejected => RedisPublishOutcome::Rejected,
                Outcome::Unconfirmed(reason) => RedisPublishOutcome::Unconfirmed(match reason {
                    Unconfirmed::Cancelled => RedisPublishUnconfirmed::Cancelled,
                    Unconfirmed::Timeout => RedisPublishUnconfirmed::Timeout,
                    Unconfirmed::Transport => RedisPublishUnconfirmed::Transport,
                }),
            },
        )
    }
}
