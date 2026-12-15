use super::{reply, Pending};
use redis::{aio::MultiplexedConnection, AsyncConnectionConfig, Value};
use rustman_protocol_api::redis::*;
use std::time::Duration;
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot, watch},
};
use tokio_util::sync::CancellationToken;

pub(super) async fn run(
    config: RedisConfig,
    mut receive: mpsc::Receiver<Pending>,
    stop: CancellationToken,
    state: &watch::Sender<RedisState>,
    ready: oneshot::Sender<Result<(), RedisError>>,
) -> Result<(), RedisError> {
    let timeout = Duration::from_millis(u64::from(config.timeout_ms));
    let client =
        redis::Client::open(config.endpoint.as_str()).map_err(|_| RedisError::Transport)?;
    let opening = async {
        let stream = TcpStream::connect(config.address()?)
            .await
            .map_err(|_| RedisError::Transport)?;
        let options = AsyncConnectionConfig::new()
            // Rustman's outer deadline must not be preempted by redis-rs's 500 ms default.
            .set_response_timeout(None)
            .set_pipeline_buffer_size(1)
            .set_concurrency_limit(1);
        MultiplexedConnection::new_with_config(
            client.get_connection_info().redis_settings(),
            stream,
            options,
        )
        .await
        .map_err(|_| RedisError::Transport)
    };
    let connection = tokio::select! {
        biased;
        _ = stop.cancelled() => Err(RedisError::Cancelled),
        result = tokio::time::timeout(timeout, opening) => result.map_err(|_| RedisError::Timeout).and_then(|r| r),
    };
    let (mut connection, driver) = match connection {
        Ok(connection) => connection,
        Err(error) => {
            let _ = ready.send(Err(error.clone()));
            return Err(error);
        }
    };
    state.send_replace(RedisState::Connected);
    if ready.send(Ok(())).is_err() {
        return Ok(());
    }
    // Poll the public driver in this task, not a detached spawn. Every exit drops its stream.
    let commands = async {
        loop {
            let Some(pending) = receive.recv().await else {
                return Ok(());
            };
            let result = tokio::time::timeout(timeout, read(&mut connection, pending.command))
                .await
                .map_err(|_| RedisError::Timeout)
                .and_then(|r| r);
            let terminal = result.as_ref().err().cloned();
            let _ = pending.reply.send(result);
            if let Some(error) = terminal {
                return Err(error);
            }
        }
    };
    tokio::select! {
        biased;
        _ = stop.cancelled() => Ok(()),
        result = commands => result,
        _ = driver => Err(RedisError::Transport),
    }
}

async fn read(
    connection: &mut MultiplexedConnection,
    request: RedisRead,
) -> Result<RedisReply, RedisError> {
    let mut command = match &request {
        RedisRead::Ping => redis::cmd("PING"),
        RedisRead::Type { key } => {
            let mut c = redis::cmd("TYPE");
            c.arg(key);
            c
        }
        RedisRead::Get { key } => {
            let mut c = redis::cmd("GET");
            c.arg(key);
            c
        }
        RedisRead::Strlen { key } => {
            let mut c = redis::cmd("STRLEN");
            c.arg(key);
            c
        }
        RedisRead::Ttl { key } => {
            let mut c = redis::cmd("TTL");
            c.arg(key);
            c
        }
        RedisRead::Scan { .. } => redis::cmd("SCAN"),
    };
    if let RedisRead::Scan {
        cursor,
        pattern,
        count,
    } = &request
    {
        command
            .arg(*cursor)
            .arg("MATCH")
            .arg(pattern)
            .arg("COUNT")
            .arg(*count);
    }
    let value: Value = match command.query_async(connection).await {
        Ok(value) => value,
        Err(error) if error.code().is_some() => {
            return reply::server_error(
                error.code().unwrap_or("ERR"),
                error.detail().unwrap_or(""),
            );
        }
        Err(_) => return Err(RedisError::Transport),
    };
    let value = reply::convert(value)?;
    if matches!(request, RedisRead::Scan { .. }) {
        reply::scan(value)
    } else {
        Ok(RedisReply::Value(value))
    }
}
