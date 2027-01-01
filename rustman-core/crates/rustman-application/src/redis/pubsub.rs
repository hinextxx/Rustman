//! Subscription leases and admission barriers, independent of Redis read clients.
use crate::{environment::TemplateContext, sockets::SocketEncodingExt};
use rustman_domain::request::{RedisDefinition, RedisSubscriptionMode};
use rustman_protocol_api::redis::{pubsub::*, *};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tokio::sync::{mpsc, oneshot, watch, Mutex as AsyncMutex};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

pub fn prepare_subscription(
    input: &RedisDefinition,
    context: &TemplateContext,
) -> Result<RedisSubscriptionBinding, String> {
    input.validate_for_save()?;
    let draft = input
        .pubsub
        .as_ref()
        .ok_or("Configure an explicit Redis subscription first")?;
    let text = context
        .resolve(&draft.channel)
        .map_err(|error| error.to_string())?;
    if text.len() > 4096 {
        return Err("Resolved subscription input exceeds 4096 bytes".into());
    }
    let bytes = draft
        .encoding
        .decode(&text)
        .map_err(|error| error.to_string())?;
    let binding = match draft.mode {
        RedisSubscriptionMode::Exact => RedisSubscriptionBinding::Exact(bytes),
        RedisSubscriptionMode::Pattern => RedisSubscriptionBinding::Pattern(bytes),
    };
    binding.validate().map_err(|error| error.to_string())?;
    Ok(binding)
}

#[derive(Clone)]
pub struct RedisPubSubService(Arc<ServiceInner>);

struct ServiceInner {
    connector: Arc<dyn RedisSubscriber>,
    stop: CancellationToken,
    tasks: TaskTracker,
    sessions: Mutex<Vec<Arc<dyn RedisSubscription>>>,
}

impl Drop for ServiceInner {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl RedisPubSubService {
    pub fn new(connector: impl RedisSubscriber + 'static) -> Self {
        Self(Arc::new(ServiceInner {
            connector: Arc::new(connector),
            stop: CancellationToken::new(),
            tasks: TaskTracker::new(),
            sessions: Mutex::new(Vec::new()),
        }))
    }

    pub async fn subscribe_definition(
        &self,
        input: &RedisDefinition,
        context: &TemplateContext,
        cancellation: CancellationToken,
    ) -> Result<(RedisSubscriptionClient, RedisSubscriptionInbox), String> {
        self.subscribe(
            super::prepare_connection(input, context)?,
            prepare_subscription(input, context)?,
            cancellation,
        )
        .await
        .map_err(|error| error.to_string())
    }

    pub async fn subscribe(
        &self,
        config: RedisConfig,
        binding: RedisSubscriptionBinding,
        cancellation: CancellationToken,
    ) -> Result<(RedisSubscriptionClient, RedisSubscriptionInbox), RedisError> {
        if config.security.is_some() {
            return Err(RedisError::Invalid(
                "Secure Redis requires scoped application preparation",
            ));
        }
        self.subscribe_prepared(config, binding, cancellation).await
    }

    pub(super) async fn subscribe_prepared(
        &self,
        config: RedisConfig,
        binding: RedisSubscriptionBinding,
        cancellation: CancellationToken,
    ) -> Result<(RedisSubscriptionClient, RedisSubscriptionInbox), RedisError> {
        config.address()?;
        binding.validate()?;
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
            // The shutdown barrier covers admitted subscribe work even if the UI drops its future.
            let _admission = admission;
            let result = owner.subscribe_owned(config, binding, attempt).await;
            let _ = send.send(result);
        });
        let result = receive.await.map_err(|_| RedisError::CleanupUnconfirmed)?;
        guard.disarm();
        result
    }

    async fn subscribe_owned(
        &self,
        config: RedisConfig,
        binding: RedisSubscriptionBinding,
        attempt: CancellationToken,
    ) -> Result<(RedisSubscriptionClient, RedisSubscriptionInbox), RedisError> {
        let authorization = super::security::authorization(&config);
        let connecting = self
            .0
            .connector
            .subscribe(config, binding.clone(), attempt.clone());
        tokio::pin!(connecting);
        let connection = tokio::select! {
            biased;
            _ = self.0.stop.cancelled() => { attempt.cancel(); connecting.await },
            _ = authorization.cancelled() => { attempt.cancel(); connecting.await },
            result = &mut connecting => result,
        }?;
        self.0
            .sessions
            .lock()
            .map_err(|_| RedisError::CleanupUnconfirmed)?
            .push(connection.session.clone());
        let lease = self.0.stop.child_token();
        let stopped = lease.clone();
        let revoked = authorization.clone();
        let closing = connection.session.clone();
        self.0.tasks.spawn(async move {
            let mut state = closing.state();
            tokio::select! {
                _ = stopped.cancelled() => {},
                _ = revoked.cancelled() => {},
                _ = state.wait_for(|s| matches!(s, RedisState::Closed(_))) => {},
            }
            let _ = closing.close().await;
        });
        let accepting = Arc::new(AtomicBool::new(true));
        let inbox = RedisSubscriptionInbox {
            id: connection.session.id(),
            state: connection.session.state(),
            receive: connection.messages,
            lease: lease.clone(),
            authorization: authorization.clone(),
            accepting: accepting.clone(),
        };
        let client = RedisSubscriptionClient(Arc::new(ClientInner {
            session: connection.session,
            binding,
            lease,
            authorization,
            accepting,
            operation: AsyncMutex::new(()),
        }));
        if self.0.stop.is_cancelled()
            || attempt.is_cancelled()
            || client.0.authorization.is_cancelled()
        {
            client.close().await?;
            return Err(RedisError::Cancelled);
        }
        Ok((client, inbox))
    }

    /// Terminal admission fence, including dropped or still-handshaking callers.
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
        let mut failure = None;
        for session in sessions {
            if let Err(error) = session.close().await {
                failure = Some(error);
            }
        }
        if let Some(error) = failure {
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
pub struct RedisSubscriptionClient(Arc<ClientInner>);

struct ClientInner {
    session: Arc<dyn RedisSubscription>,
    binding: RedisSubscriptionBinding,
    lease: CancellationToken,
    authorization: CancellationToken,
    accepting: Arc<AtomicBool>,
    operation: AsyncMutex<()>,
}

impl Drop for ClientInner {
    fn drop(&mut self) {
        self.accepting.store(false, Ordering::Release);
        self.lease.cancel();
    }
}

impl RedisSubscriptionClient {
    pub fn id(&self) -> u64 {
        self.0.session.id()
    }
    pub fn binding(&self) -> &RedisSubscriptionBinding {
        &self.0.binding
    }
    pub fn state(&self) -> watch::Receiver<RedisState> {
        self.0.session.state()
    }
    pub fn accepts(&self, push: &RedisPush) -> bool {
        push.session_id == self.id()
            && !self.0.lease.is_cancelled()
            && !self.0.authorization.is_cancelled()
            && self.0.accepting.load(Ordering::Acquire)
            && *self.state().borrow() == RedisState::Connected
    }

    pub async fn unsubscribe(&self, cancellation: CancellationToken) -> Result<(), RedisError> {
        let _operation = self.0.operation.try_lock().map_err(|_| RedisError::Busy)?;
        if cancellation.is_cancelled() || self.0.authorization.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        if self.0.lease.is_cancelled() || *self.state().borrow() != RedisState::Connected {
            return Err(RedisError::Closed);
        }
        // Fence delivery immediately without cancelling the broker removal acknowledgement.
        self.0.accepting.store(false, Ordering::Release);
        let guard = self.0.lease.clone().drop_guard();
        let result = self.0.session.unsubscribe(cancellation).await;
        self.close().await?;
        guard.disarm();
        result
    }

    pub async fn close(&self) -> Result<(), RedisError> {
        self.0.accepting.store(false, Ordering::Release);
        self.0.lease.cancel();
        self.0.session.close().await
    }
}

/// Does not retain a client owner; last-client drop still cancels a pending receive.
pub struct RedisSubscriptionInbox {
    id: u64,
    receive: mpsc::Receiver<RedisPush>,
    state: watch::Receiver<RedisState>,
    lease: CancellationToken,
    authorization: CancellationToken,
    accepting: Arc<AtomicBool>,
}

impl RedisSubscriptionInbox {
    fn active(&self) -> bool {
        !self.lease.is_cancelled()
            && !self.authorization.is_cancelled()
            && self.accepting.load(Ordering::Acquire)
            && *self.state.borrow() == RedisState::Connected
    }

    pub async fn recv(&mut self) -> Option<RedisPush> {
        loop {
            if !self.active() {
                // Removal fences delivery before its ACK; do not close the driver's inbox yet.
                if self.lease.is_cancelled()
                    || self.authorization.is_cancelled()
                    || matches!(*self.state.borrow(), RedisState::Closed(_))
                {
                    self.receive.close();
                }
                while self.receive.try_recv().is_ok() {}
                return None;
            }
            let push = tokio::select! {
                biased;
                _ = self.lease.cancelled() => continue,
                _ = self.authorization.cancelled() => continue,
                result = self.state.changed() => { if result.is_err() { return None; } continue; },
                push = self.receive.recv() => push?,
            };
            if self.active() && push.session_id == self.id {
                return Some(push);
            }
        }
    }
}
