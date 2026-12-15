//! One typed SET through upstream encoding and a locally owned one-shot driver.
use super::one_shot::{self, Outcome, Unconfirmed};
use async_trait::async_trait;
use redis::Value;
use rustman_protocol_api::redis::{RedisConfig, RedisError, write::*};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct RedisWriteAdapter;

#[async_trait]
impl RedisWriter for RedisWriteAdapter {
    async fn set(
        &self,
        config: RedisConfig,
        command: RedisSet,
        cancellation: CancellationToken,
    ) -> Result<RedisWriteOutcome, RedisError> {
        command.validate()?;
        let mut wire = redis::cmd("SET");
        wire.arg(command.key).arg(command.value);
        match command.condition {
            RedisSetCondition::Always => (),
            RedisSetCondition::IfAbsent => {
                wire.arg("NX");
            }
            RedisSetCondition::IfPresent => {
                wire.arg("XX");
            }
        }
        match command.expiry {
            RedisSetExpiry::Keep => {
                wire.arg("KEEPTTL");
            }
            RedisSetExpiry::Persistent => (),
            RedisSetExpiry::AfterMillis(ms) => {
                wire.arg("PX").arg(ms);
            }
        }
        Ok(match one_shot::execute(config, wire, cancellation).await? {
            Outcome::Reply(Value::Okay) => RedisWriteOutcome::Applied,
            Outcome::Reply(Value::Nil) if command.condition != RedisSetCondition::Always => {
                RedisWriteOutcome::ConditionNotMet
            }
            Outcome::Reply(_) => {
                RedisWriteOutcome::Unconfirmed(RedisWriteUnconfirmed::InvalidReply)
            }
            Outcome::Rejected => RedisWriteOutcome::Rejected,
            Outcome::Unconfirmed(reason) => RedisWriteOutcome::Unconfirmed(match reason {
                Unconfirmed::Cancelled => RedisWriteUnconfirmed::Cancelled,
                Unconfirmed::Timeout => RedisWriteUnconfirmed::Timeout,
                Unconfirmed::Transport => RedisWriteUnconfirmed::Transport,
            }),
        })
    }
}
