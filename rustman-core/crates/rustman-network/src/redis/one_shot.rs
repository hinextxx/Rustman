//! Private driver ownership shared by typed single-command adapters.
use super::Permit;
use redis::{AsyncConnectionConfig, Cmd, Value, aio::MultiplexedConnection};
use rustman_protocol_api::redis::{RedisConfig, RedisError};
use std::time::Duration;
use tokio::net::TcpStream;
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
    let client =
        redis::Client::open(config.endpoint.as_str()).map_err(|_| RedisError::Transport)?;
    let opening = async {
        let stream = TcpStream::connect(config.address()?)
            .await
            .map_err(|_| RedisError::Transport)?;
        MultiplexedConnection::new_with_config(
            client.get_connection_info().redis_settings(),
            stream,
            AsyncConnectionConfig::new()
                .set_response_timeout(None)
                .set_pipeline_buffer_size(1)
                .set_concurrency_limit(1),
        )
        .await
        .map_err(|_| RedisError::Transport)
    };
    let (mut connection, driver) = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(RedisError::Cancelled),
        result = tokio::time::timeout(timeout, opening) => result.map_err(|_| RedisError::Timeout)??,
    };
    if cancellation.is_cancelled() {
        return Err(RedisError::Cancelled);
    }
    // From command admission onward a lost reply cannot establish whether the peer applied it.
    let outcome = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Outcome::Unconfirmed(Unconfirmed::Cancelled),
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
