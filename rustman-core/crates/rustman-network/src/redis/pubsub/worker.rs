use super::{connection, Removal};
use redis::{aio::MultiplexedConnection, ProtocolVersion, PushInfo, PushKind, Value};
use rustman_protocol_api::redis::{pubsub::*, *};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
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
    let authorization = connection::authorization(&config);
    let push_authorization = authorization.clone();
    let options = connection::options().set_push_sender(move |push: PushInfo| {
        if push_authorization.is_cancelled() {
            return Err(redis::aio::SendError);
        }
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
    let connection = connection::open(config, options, ProtocolVersion::RESP3, &stop).await;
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
        if authorization.is_cancelled() || stop.is_cancelled() {
            let _ = ready.send(Err(RedisError::Cancelled));
            return Err(RedisError::Cancelled);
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
        _ = authorization.cancelled() => Err(RedisError::Cancelled),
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
    // The convenience methods discard the response. Require the matching RESP3
    // acknowledgement and count before publishing Connected or successful removal.
    let (command, expected, channel) = match (binding, add) {
        (RedisSubscriptionBinding::Exact(c), true) => ("SUBSCRIBE", PushKind::Subscribe, c),
        (RedisSubscriptionBinding::Exact(c), false) => ("UNSUBSCRIBE", PushKind::Unsubscribe, c),
        (RedisSubscriptionBinding::Pattern(p), true) => ("PSUBSCRIBE", PushKind::PSubscribe, p),
        (RedisSubscriptionBinding::Pattern(p), false) => {
            ("PUNSUBSCRIBE", PushKind::PUnsubscribe, p)
        }
    };
    let ack: Value = redis::cmd(command)
        .arg(channel.as_slice())
        .query_async(connection)
        .await
        .map_err(connection::server_failure)?;
    if let Value::Push { kind, data } = ack {
        if kind == expected
            && matches!(data.as_slice(), [Value::BulkString(actual), Value::Int(count)]
                if actual == channel && *count == i64::from(add))
        {
            return Ok(());
        }
    }
    Err(RedisError::InvalidReply)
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
