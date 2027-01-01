//! Private driver ownership shared by typed single-command adapters.
use super::{connection, Permit};
use redis::{Cmd, ProtocolVersion, Value};
use rustman_protocol_api::redis::{RedisConfig, RedisError};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub(super) enum Unconfirmed {
    Cancelled,
    Timeout,
    Transport,
}

pub(super) enum Outcome {
    Reply(Value),
    Rejected,
    Unconfirmed(Unconfirmed),
}

pub(super) async fn execute(
    config: RedisConfig,
    command: Cmd,
    cancellation: CancellationToken,
) -> Result<Outcome, RedisError> {
    config.address()?;
    if cancellation.is_cancelled() {
        return Err(RedisError::Cancelled);
    }
    let _permit = Permit::acquire()?;
    let timeout = Duration::from_millis(u64::from(config.timeout_ms));
    let authorization = connection::authorization(&config);
    let (mut connection, driver) = connection::open(
        config,
        connection::options(),
        ProtocolVersion::RESP2,
        &cancellation,
    )
    .await?;
    if cancellation.is_cancelled() || authorization.is_cancelled() {
        return Err(RedisError::Cancelled);
    }
    // From command admission onward a lost reply cannot establish whether the peer applied it.
    let outcome = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Outcome::Unconfirmed(Unconfirmed::Cancelled),
        _ = authorization.cancelled() => Outcome::Unconfirmed(Unconfirmed::Cancelled),
        result = tokio::time::timeout(timeout, command.query_async::<Value>(&mut connection)) => match result {
            Ok(Ok(reply)) => Outcome::Reply(reply),
            Ok(Err(error)) if error.code().is_some() => Outcome::Rejected,
            Ok(Err(_)) => Outcome::Unconfirmed(Unconfirmed::Transport),
            Err(_) => Outcome::Unconfirmed(Unconfirmed::Timeout),
        },
        _ = driver => Outcome::Unconfirmed(Unconfirmed::Transport),
    };
    Ok(outcome)
}
