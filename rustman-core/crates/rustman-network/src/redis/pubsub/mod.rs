//! One immutable binding and one upstream driver per owned subscription.
mod worker;

use super::{connection, Permit};
use async_trait::async_trait;
use rustman_protocol_api::redis::{pubsub::*, *};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

type Removal = oneshot::Sender<Result<(), RedisError>>;

struct Session {
    id: u64,
    removing: AtomicBool,
    commands: mpsc::Sender<Removal>,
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
pub struct RedisPubSubAdapter;

#[async_trait]
impl RedisSubscriber for RedisPubSubAdapter {
    async fn subscribe(
        &self,
        config: RedisConfig,
        binding: RedisSubscriptionBinding,
        cancellation: CancellationToken,
    ) -> Result<RedisSubscriptionConnection, RedisError> {
        config.address()?;
        binding.validate()?;
        if cancellation.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        let permit = Permit::acquire()?;
        let id = NEXT_SESSION
            .try_update(Ordering::AcqRel, Ordering::Acquire, |id| id.checked_add(1))
            .map_err(|_| RedisError::Invalid("Redis subscription identity exhausted"))?;
        let stop = CancellationToken::new();
        let guard = stop.clone().drop_guard();
        let (commands, receive) = mpsc::channel(1);
        let (messages, notifications) = mpsc::channel(MAX_REDIS_PUSHES);
        let (state, observed) = watch::channel(RedisState::Connecting);
        let (ready, start) = oneshot::channel();
        let session = Arc::new(Session {
            id,
            removing: AtomicBool::new(false),
            commands,
            stop: stop.clone(),
            authorization: connection::authorization(&config),
            state: observed,
        });
        tokio::spawn(async move {
            let result = worker::run(worker::Work {
                id,
                config,
                binding,
                receive,
                messages,
                stop,
                state: &state,
                ready,
            })
            .await;
            // Closed is published only after the local upstream driver/socket is dropped.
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
        Ok(RedisSubscriptionConnection {
            session,
            messages: notifications,
        })
    }
}

#[async_trait]
impl RedisSubscription for Session {
    fn id(&self) -> u64 {
        self.id
    }

    fn state(&self) -> watch::Receiver<RedisState> {
        self.state.clone()
    }

    async fn unsubscribe(&self, cancellation: CancellationToken) -> Result<(), RedisError> {
        if cancellation.is_cancelled() || self.authorization.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        if self.stop.is_cancelled() || *self.state.borrow() != RedisState::Connected {
            return Err(RedisError::Closed);
        }
        if self.removing.swap(true, Ordering::AcqRel) {
            return Err(RedisError::Busy);
        }
        let (send, reply) = oneshot::channel();
        self.commands
            .try_send(send)
            .map_err(|_| RedisError::Closed)?;
        let guard = self.stop.clone().drop_guard();
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(RedisError::Cancelled),
            _ = self.authorization.cancelled() => Err(RedisError::Cancelled),
            result = reply => result.unwrap_or(Err(RedisError::Closed)),
        };
        self.close().await?;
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
