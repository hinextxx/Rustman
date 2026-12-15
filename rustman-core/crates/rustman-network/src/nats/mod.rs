//! Public upstream APIs on a dedicated runtime: detached NATS tasks never own the GUI runtime.
mod jetstream;
mod security;
mod worker;

use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};
use std::time::Duration;

use async_trait::async_trait;
use rustman_protocol_api::nats::*;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

static LIVE_SESSIONS: AtomicUsize = AtomicUsize::new(0);
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

struct Permit;
impl Permit {
    fn acquire() -> Result<Self, NatsError> {
        LIVE_SESSIONS
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_NATS_SESSIONS).then_some(count + 1)
            })
            .map(|_| Self)
            .map_err(|_| NatsError::Busy)
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        LIVE_SESSIONS.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Pending {
    command: NatsCommand,
    reply: oneshot::Sender<Result<NatsOutcome, NatsError>>,
}

struct Session {
    commands: mpsc::Sender<Pending>,
    stop: CancellationToken,
    state: watch::Receiver<NatsState>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[derive(Default)]
pub struct NatsAdapter;

#[async_trait]
impl NatsConnector for NatsAdapter {
    async fn connect(
        &self,
        config: NatsConfig,
        cancellation: CancellationToken,
    ) -> Result<NatsConnection, NatsError> {
        config.validate()?;
        if cancellation.is_cancelled() {
            return Err(NatsError::Cancelled);
        }
        let permit = Permit::acquire()?;
        let session_id = NEXT_SESSION
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |id| id.checked_add(1))
            .map_err(|_| NatsError::Invalid("NATS session identity exhausted"))?;
        let stop = CancellationToken::new();
        let (commands, receive) = mpsc::channel(1);
        let (messages, notifications) = mpsc::channel(MAX_NATS_MESSAGES);
        let (state, observed) = watch::channel(NatsState::Connecting);
        let (ready, start) = oneshot::channel();
        let session = Arc::new(Session {
            commands,
            stop: stop.clone(),
            state: observed,
        });
        let guard = stop.clone().drop_guard();
        std::thread::Builder::new()
            .name("rustman-nats".into())
            .spawn(move || {
                let result = (|| {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|_| NatsError::Transport)?;
                    let result = runtime.block_on(worker::run(
                        session_id, config, receive, messages, stop, &state, ready,
                    ));
                    // Drop cancels upstream reconnect and detached connection tasks before acknowledging cleanup.
                    drop(runtime);
                    result
                })();
                drop(permit);
                state.send_replace(NatsState::Closed(result.err()));
            })
            .map_err(|_| NatsError::Transport)?;
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(NatsError::Cancelled),
            result = start => result.unwrap_or(Err(NatsError::Transport)),
        };
        if let Err(error) = result {
            session.close().await?;
            return Err(error);
        }
        guard.disarm();
        Ok(NatsConnection {
            session,
            messages: notifications,
        })
    }
}

#[async_trait]
impl NatsSession for Session {
    fn state(&self) -> watch::Receiver<NatsState> {
        self.state.clone()
    }

    async fn execute(
        &self,
        command: NatsCommand,
        cancellation: CancellationToken,
    ) -> Result<NatsOutcome, NatsError> {
        command.validate()?;
        if cancellation.is_cancelled() {
            return Err(NatsError::Cancelled);
        }
        if self.stop.is_cancelled() || *self.state.borrow() != NatsState::Connected {
            return Err(NatsError::Closed);
        }
        let (reply, receive) = oneshot::channel();
        self.commands
            .try_send(Pending { command, reply })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => NatsError::Busy,
                mpsc::error::TrySendError::Closed(_) => NatsError::Closed,
            })?;
        // Cancellation after admission closes the session, including any uncertain publish/request.
        let guard = self.stop.clone().drop_guard();
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                self.close().await?;
                return Err(NatsError::Cancelled);
            }
            result = receive => result.unwrap_or(Err(NatsError::Closed)),
        };
        guard.disarm();
        result
    }

    async fn close(&self) -> Result<(), NatsError> {
        self.stop.cancel();
        let mut state = self.state.clone();
        tokio::time::timeout(
            Duration::from_secs(5),
            state.wait_for(|s| matches!(s, NatsState::Closed(_))),
        )
        .await
        .map_err(|_| NatsError::CleanupUnconfirmed)?
        .map_err(|_| NatsError::CleanupUnconfirmed)?;
        Ok(())
    }
}
