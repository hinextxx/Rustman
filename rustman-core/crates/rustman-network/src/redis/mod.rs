//! redis-rs public driver owned by one cancellable task; no reconnect or replay.
mod connection;
mod one_shot;
mod publication;
mod pubsub;
mod reply;
mod worker;
mod write;
pub use publication::RedisPublishAdapter;
pub use pubsub::RedisPubSubAdapter;
pub use write::RedisWriteAdapter;

use async_trait::async_trait;
use rustman_protocol_api::redis::*;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

static LIVE_SESSIONS: AtomicUsize = AtomicUsize::new(0);

struct Permit;
impl Permit {
    fn acquire() -> Result<Self, RedisError> {
        LIVE_SESSIONS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_REDIS_SESSIONS).then_some(count + 1)
            })
            .map(|_| Self)
            .map_err(|_| RedisError::Busy)
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        LIVE_SESSIONS.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Pending {
    command: RedisRead,
    reply: oneshot::Sender<Result<RedisReply, RedisError>>,
}

struct Session {
    commands: mpsc::Sender<Pending>,
    stop: CancellationToken,
    authorization: CancellationToken,
    state: watch::Receiver<RedisState>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[derive(Default)]
pub struct RedisAdapter;

#[async_trait]
impl RedisConnector for RedisAdapter {
    async fn connect(
        &self,
        config: RedisConfig,
        cancellation: CancellationToken,
    ) -> Result<Arc<dyn RedisSession>, RedisError> {
        config.address()?;
        if cancellation.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        let permit = Permit::acquire()?;
        let stop = CancellationToken::new();
        let guard = stop.clone().drop_guard();
        let (commands, receive) = mpsc::channel(1);
        let (state, observed) = watch::channel(RedisState::Connecting);
        let (ready, start) = oneshot::channel();
        let session = Arc::new(Session {
            commands,
            stop: stop.clone(),
            authorization: connection::authorization(&config),
            state: observed,
        });
        tokio::spawn(async move {
            let result = worker::run(config, receive, stop, &state, ready).await;
            // run owns and drops the upstream driver and socket before Closed is observable.
            drop(permit);
            state.send_replace(RedisState::Closed(result.err()));
        });
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(RedisError::Cancelled),
            _ = session.authorization.cancelled() => Err(RedisError::Cancelled),
            result = start => result.unwrap_or(Err(RedisError::Transport)),
        };
        if let Err(error) = result {
            session.close().await?;
            return Err(error);
        }
        guard.disarm();
        Ok(session)
    }
}

#[async_trait]
impl RedisSession for Session {
    fn state(&self) -> watch::Receiver<RedisState> {
        self.state.clone()
    }

    async fn read(
        &self,
        command: RedisRead,
        cancellation: CancellationToken,
    ) -> Result<RedisReply, RedisError> {
        command.validate()?;
        if cancellation.is_cancelled() || self.authorization.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        if self.stop.is_cancelled() || *self.state.borrow() != RedisState::Connected {
            return Err(RedisError::Closed);
        }
        let (reply, receive) = oneshot::channel();
        self.commands
            .try_send(Pending { command, reply })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => RedisError::Busy,
                mpsc::error::TrySendError::Closed(_) => RedisError::Closed,
            })?;
        // Dropping an admitted read cancels its exact connection, never its neighbor.
        let guard = self.stop.clone().drop_guard();
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                self.close().await?;
                return Err(RedisError::Cancelled);
            },
            _ = self.authorization.cancelled() => {
                self.close().await?;
                return Err(RedisError::Cancelled);
            },
            result = receive => result.unwrap_or(Err(RedisError::Closed)),
        };
        guard.disarm();
        result
    }

    async fn close(&self) -> Result<(), RedisError> {
        self.stop.cancel();
        let mut state = self.state.clone();
        tokio::time::timeout(
            Duration::from_secs(5),
            state.wait_for(|s| matches!(s, RedisState::Closed(_))),
        )
        .await
        .map_err(|_| RedisError::CleanupUnconfirmed)?
        .map_err(|_| RedisError::CleanupUnconfirmed)?;
        Ok(())
    }
}
