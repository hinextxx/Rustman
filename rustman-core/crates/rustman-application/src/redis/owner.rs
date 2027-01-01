use rustman_domain::{CommandId, SessionId};
use rustman_protocol_api::redis::*;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{oneshot, watch, Mutex as AsyncMutex};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(Clone)]
pub struct RedisService(Arc<ServiceInner>);

struct ServiceInner {
    connector: Arc<dyn RedisConnector>,
    stop: CancellationToken,
    tasks: TaskTracker,
    sessions: Mutex<Vec<Arc<dyn RedisSession>>>,
}
impl Drop for ServiceInner {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl RedisService {
    pub fn new(connector: impl RedisConnector + 'static) -> Self {
        Self(Arc::new(ServiceInner {
            connector: Arc::new(connector),
            stop: CancellationToken::new(),
            tasks: TaskTracker::new(),
            sessions: Mutex::new(Vec::new()),
        }))
    }

    pub async fn connect(
        &self,
        config: RedisConfig,
        cancellation: CancellationToken,
    ) -> Result<RedisClient, RedisError> {
        if config.security.is_some() {
            return Err(RedisError::Invalid(
                "Secure Redis requires scoped application preparation",
            ));
        }
        self.connect_prepared(config, cancellation).await
    }

    pub(super) async fn connect_prepared(
        &self,
        config: RedisConfig,
        cancellation: CancellationToken,
    ) -> Result<RedisClient, RedisError> {
        config.address()?;
        if cancellation.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        let admission = {
            let mut sessions = self
                .0
                .sessions
                .lock()
                .map_err(|_| RedisError::CleanupUnconfirmed)?;
            if self.0.stop.is_cancelled() {
                return Err(RedisError::Closed);
            }
            sessions.retain(|session| !matches!(*session.state().borrow(), RedisState::Closed(_)));
            if sessions.len() >= MAX_REDIS_SESSIONS || self.0.tasks.len() >= MAX_REDIS_SESSIONS {
                return Err(RedisError::Busy);
            }
            self.0.tasks.token()
        };
        let attempt = cancellation.child_token();
        let guard = attempt.clone().drop_guard();
        let (send, receive) = oneshot::channel();
        let owner = self.clone();
        tokio::spawn(async move {
            // Caller cancellation cannot detach admitted work from the shutdown barrier.
            let _admission = admission;
            let result = owner.connect_owned(config, attempt).await;
            let _ = send.send(result);
        });
        let result = receive.await.map_err(|_| RedisError::CleanupUnconfirmed)?;
        guard.disarm();
        result
    }

    async fn connect_owned(
        &self,
        config: RedisConfig,
        attempt: CancellationToken,
    ) -> Result<RedisClient, RedisError> {
        let authorization = super::security::authorization(&config);
        let connecting = self.0.connector.connect(config, attempt.clone());
        tokio::pin!(connecting);
        let session = tokio::select! {
            biased;
            _=self.0.stop.cancelled()=>{ attempt.cancel(); connecting.await },
            _=authorization.cancelled()=>{ attempt.cancel(); connecting.await },
            result=&mut connecting=>result,
        }?;
        self.0
            .sessions
            .lock()
            .map_err(|_| RedisError::CleanupUnconfirmed)?
            .push(session.clone());
        let lease = self.0.stop.child_token();
        let stopped = lease.clone();
        let revoked = authorization.clone();
        let closing = session.clone();
        self.0.tasks.spawn(async move {
            let mut state = closing.state();
            tokio::select! {
                _=stopped.cancelled()=>{},
                _=revoked.cancelled()=>{},
                _=state.wait_for(|s|matches!(s,RedisState::Closed(_)))=>{},
            }
            let _ = closing.close().await;
        });
        let client = RedisClient(Arc::new(ClientInner {
            session,
            authorization,
            lease,
            operation: AsyncMutex::new(()),
            id: SessionId::new(),
            continuation: Mutex::new(None),
        }));
        if self.0.stop.is_cancelled()
            || attempt.is_cancelled()
            || client.0.authorization.is_cancelled()
        {
            client.close().await?;
            return Err(RedisError::Cancelled);
        }
        Ok(client)
    }

    pub async fn shutdown(&self) -> Result<(), RedisError> {
        {
            let _admission = self
                .0
                .sessions
                .lock()
                .map_err(|_| RedisError::CleanupUnconfirmed)?;
            self.0.stop.cancel();
            self.0.tasks.close();
        }
        self.0.tasks.wait().await;
        let sessions = self
            .0
            .sessions
            .lock()
            .map_err(|_| RedisError::CleanupUnconfirmed)?
            .clone();
        let mut error = None;
        for session in sessions {
            if let Err(failure) = session.close().await {
                error = Some(failure);
            }
        }
        if let Some(error) = error {
            return Err(error);
        }
        self.0
            .sessions
            .lock()
            .map_err(|_| RedisError::CleanupUnconfirmed)?
            .clear();
        Ok(())
    }
}

#[derive(Clone)]
pub struct RedisClient(Arc<ClientInner>);
struct ClientInner {
    id: SessionId,
    session: Arc<dyn RedisSession>,
    lease: CancellationToken,
    authorization: CancellationToken,
    operation: AsyncMutex<()>,
    continuation: Mutex<Option<RedisScanContinuation>>,
}
impl Drop for ClientInner {
    fn drop(&mut self) {
        self.lease.cancel();
    }
}

/// Opaque exact-client, exact-page capability. It is neither saved nor transferable.
#[derive(Clone, PartialEq, Eq)]
pub struct RedisScanContinuation {
    owner: SessionId,
    page: CommandId,
    cursor: u64,
    pattern: Vec<u8>,
    count: u16,
}
impl RedisScanContinuation {
    pub fn matches(&self, request: &RedisRead) -> bool {
        matches!(request, RedisRead::Scan {cursor:0, pattern, count} if *pattern==self.pattern && *count==self.count)
    }
}

pub struct ReadObservation {
    pub command: RedisRead,
    pub reply: RedisReply,
    pub elapsed: Duration,
    pub next: Option<RedisScanContinuation>,
}

impl RedisClient {
    pub fn state(&self) -> watch::Receiver<RedisState> {
        self.0.session.state()
    }

    pub async fn read(
        &self,
        command: RedisRead,
        cancellation: CancellationToken,
    ) -> Result<ReadObservation, RedisError> {
        self.execute(command, None, cancellation).await
    }

    pub async fn next_page(
        &self,
        page: RedisScanContinuation,
        expected: RedisRead,
        cancellation: CancellationToken,
    ) -> Result<ReadObservation, RedisError> {
        if !page.matches(&expected) {
            return Err(RedisError::Invalid(
                "SCAN inputs changed; execute a new scan from cursor zero",
            ));
        }
        self.execute(expected, Some(page), cancellation).await
    }

    async fn execute(
        &self,
        mut command: RedisRead,
        page: Option<RedisScanContinuation>,
        cancellation: CancellationToken,
    ) -> Result<ReadObservation, RedisError> {
        command.validate()?;
        let _operation = self.0.operation.try_lock().map_err(|_| RedisError::Busy)?;
        if self.0.lease.is_cancelled() || *self.state().borrow() != RedisState::Connected {
            return Err(RedisError::Closed);
        }
        if cancellation.is_cancelled() || self.0.authorization.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        {
            let mut current = self.0.continuation.lock().map_err(|_| RedisError::Closed)?;
            if let Some(page) = page {
                if page.owner != self.0.id || current.as_ref() != Some(&page) {
                    return Err(RedisError::Invalid(
                        "SCAN page belongs to an old operation or another connection",
                    ));
                }
                command = RedisRead::Scan {
                    cursor: page.cursor,
                    pattern: page.pattern,
                    count: page.count,
                };
            } else if matches!(&command,RedisRead::Scan {cursor,..} if *cursor!=0) {
                return Err(RedisError::Invalid(
                    "Begin SCAN at zero or continue an acknowledged page",
                ));
            }
            *current = None;
        }
        let started = Instant::now();
        let reply = self.0.session.read(command.clone(), cancellation).await?;
        if self.0.authorization.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        let next = match (&command, &reply) {
            (RedisRead::Scan { pattern, count, .. }, RedisReply::ScanPage { cursor, .. })
                if *cursor != 0 =>
            {
                Some(RedisScanContinuation {
                    owner: self.0.id,
                    page: CommandId::new(),
                    cursor: *cursor,
                    pattern: pattern.clone(),
                    count: *count,
                })
            }
            _ => None,
        };
        *self.0.continuation.lock().map_err(|_| RedisError::Closed)? = next.clone();
        Ok(ReadObservation {
            command,
            reply,
            elapsed: started.elapsed(),
            next,
        })
    }

    pub async fn close(&self) -> Result<(), RedisError> {
        self.0.lease.cancel();
        self.0.session.close().await?;
        *self
            .0
            .continuation
            .lock()
            .map_err(|_| RedisError::CleanupUnconfirmed)? = None;
        Ok(())
    }
}
