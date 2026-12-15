use super::Removal;
use redis::{
    aio::MultiplexedConnection, AsyncConnectionConfig, ProtocolVersion, PushInfo, PushKind, Value,
};
use rustman_protocol_api::redis::{pubsub::*, *};
use std::time::Duration;
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot, watch},
};
use tokio_util::sync::CancellationToken;

pub(super) struct Work<'a> {
    pub id: u64,
    pub config: RedisConfig,
    pub binding: RedisSubscriptionBinding,
    pub receive: mpsc::Receiver<Removal>,
    pub messages: mpsc::Sender<RedisPush>,
    pub stop: CancellationToken,
    pub state: &'a watch::Sender<RedisState>,
    pub ready: oneshot::Sender<Result<(), RedisError>>,
}

pub(super) async fn run(work: Work<'_>) -> Result<(), RedisError> {
    let Work {
        id,
        config,
        binding,
        mut receive,
        messages,
        stop,
        state,
        ready,
    } = work;
    let timeout = Duration::from_millis(u64::from(config.timeout_ms));
    let (failure, mut failed) = watch::channel(None);
    let send = messages.clone();
    let expected = binding.clone();
    let options = AsyncConnectionConfig::new()
        // The owned deadline includes cleanup; do not inherit redis-rs's shorter default.
        .set_response_timeout(None)
        .set_pipeline_buffer_size(1)
        .set_concurrency_limit(1)
        .set_push_sender(move |push: PushInfo| {
            let result = convert(id, &expected, push).and_then(|message| {
                if let Some(message) = message {
                    send.try_send(message).map_err(|error| match error {
                        mpsc::error::TrySendError::Full(_) => RedisError::PushOverflow,
                        mpsc::error::TrySendError::Closed(_) => RedisError::Closed,
                    })?;
                }
                Ok(())
            });
            result.map_err(|error| {
                // redis-rs ignores callback errors; the owner observes and terminates explicitly.
                failure.send_if_modified(|first| {
                    if first.is_some() {
                        false
                    } else {
                        *first = Some(error);
                        true
                    }
                });
                redis::aio::SendError
            })
        });
    let client =
        redis::Client::open(config.endpoint.as_str()).map_err(|_| RedisError::Transport)?;
    let settings = client
        .get_connection_info()
        .redis_settings()
        .clone()
        .set_protocol(ProtocolVersion::RESP3);
    let opening = async {
        let stream = TcpStream::connect(config.address()?)
            .await
            .map_err(|_| RedisError::Transport)?;
        MultiplexedConnection::new_with_config(&settings, stream, options)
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
    let commands = async {
        let subscribed =
            tokio::time::timeout(timeout, set_binding(&mut connection, &binding, true))
                .await
                .map_err(|_| RedisError::Timeout)
                .and_then(|r| r);
        if let Err(error) = subscribed {
            let _ = ready.send(Err(error.clone()));
            return Err(error);
        }
        state.send_replace(RedisState::Connected);
        if ready.send(Ok(())).is_err() {
            return Ok(());
        }
        if let Some(reply) = receive.recv().await {
            let result =
                tokio::time::timeout(timeout, set_binding(&mut connection, &binding, false))
                    .await
                    .map_err(|_| RedisError::Timeout)
                    .and_then(|r| r);
            let terminal = result.clone();
            let _ = reply.send(result);
            return terminal;
        }
        Ok(())
    };
    tokio::select! {
        biased;
        _ = stop.cancelled() => Ok(()),
        failure = failed.wait_for(|failure| failure.is_some()) =>
            Err(failure.ok().and_then(|failure| failure.clone()).unwrap_or(RedisError::Closed)),
        _ = messages.closed() => Ok(()),
        result = commands => result,
        _ = driver => Err(RedisError::Transport),
    }
}

async fn set_binding(
    connection: &mut MultiplexedConnection,
    binding: &RedisSubscriptionBinding,
    add: bool,
) -> Result<(), RedisError> {
    match (binding, add) {
        (RedisSubscriptionBinding::Exact(channel), true) => connection.subscribe(channel).await,
        (RedisSubscriptionBinding::Exact(channel), false) => connection.unsubscribe(channel).await,
        (RedisSubscriptionBinding::Pattern(pattern), true) => connection.psubscribe(pattern).await,
        (RedisSubscriptionBinding::Pattern(pattern), false) => {
            connection.punsubscribe(pattern).await
        }
    }
    .map_err(|_| RedisError::Transport)
}

fn convert(
    id: u64,
    binding: &RedisSubscriptionBinding,
    push: PushInfo,
) -> Result<Option<RedisPush>, RedisError> {
    if matches!(
        push.kind,
        PushKind::Subscribe
            | PushKind::PSubscribe
            | PushKind::Unsubscribe
            | PushKind::PUnsubscribe
            | PushKind::Disconnection
    ) {
        return Ok(None);
    }
    let expected_fields = match (&push.kind, binding) {
        (PushKind::Message, RedisSubscriptionBinding::Exact(_)) => 2,
        (PushKind::PMessage, RedisSubscriptionBinding::Pattern(_)) => 3,
        _ => return Err(RedisError::InvalidReply),
    };
    if push.data.len() != expected_fields {
        return Err(RedisError::InvalidReply);
    }
    let bytes = push
        .data
        .iter()
        .try_fold(0usize, |sum, value| match value {
            Value::BulkString(bytes) => Ok(sum.saturating_add(bytes.len())),
            _ => Err(RedisError::InvalidReply),
        })?;
    if bytes > MAX_REDIS_REPLY_BYTES {
        return Err(RedisError::ReplyTooLarge);
    }
    let mut fields = push.data.into_iter().map(|value| match value {
        Value::BulkString(bytes) => bytes,
        _ => unreachable!("validated byte-only message"),
    });
    let pattern = if expected_fields == 3 {
        fields.next()
    } else {
        None
    };
    let channel = fields.next().expect("validated channel");
    let payload = fields.next().expect("validated payload");
    let matches = match binding {
        RedisSubscriptionBinding::Exact(expected) => *expected == channel,
        RedisSubscriptionBinding::Pattern(expected) => pattern.as_ref() == Some(expected),
    };
    if !matches {
        return Err(RedisError::InvalidReply);
    }
    Ok(Some(RedisPush {
        session_id: id,
        channel,
        pattern,
        payload,
    }))
}
