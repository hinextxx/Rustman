//! Explicit application ownership survives dropped UI work until cleanup is acknowledged.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use rustman_protocol_api::nats::*;
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot, watch};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(Clone)]
pub struct NatsService(Arc<ServiceInner>);

struct ServiceInner {
    artifacts: Option<Arc<dyn crate::preparation::ArtifactReader>>,
    credentials: super::NatsCredentials,
    connector: Arc<dyn NatsConnector>,
    stop: CancellationToken,
    tasks: TaskTracker,
    sessions: Mutex<Vec<Arc<dyn NatsSession>>>,
}

impl Drop for ServiceInner {
    fn drop(&mut self) {
        self.stop.cancel();
        let _ = self.credentials.clear_all();
    }
}

impl NatsService {
    pub fn new(connector: impl NatsConnector + 'static) -> Self {
        Self::configured(connector, None)
    }

    pub fn with_artifacts(
        connector: impl NatsConnector + 'static,
        artifacts: impl crate::preparation::ArtifactReader + 'static,
    ) -> Self {
        Self::configured(connector, Some(Arc::new(artifacts)))
    }

    fn configured(
        connector: impl NatsConnector + 'static,
        artifacts: Option<Arc<dyn crate::preparation::ArtifactReader>>,
    ) -> Self {
        Self(Arc::new(ServiceInner {
            artifacts,
            credentials: super::NatsCredentials::default(),
            connector: Arc::new(connector),
            stop: CancellationToken::new(),
            tasks: TaskTracker::new(),
            sessions: Mutex::new(Vec::new()),
        }))
    }

    pub fn credentials(&self) -> super::NatsCredentials {
        self.0.credentials.clone()
    }

    pub async fn connect_definition(
        &self,
        definition: &rustman_domain::request::NatsDefinition,
        context: &crate::environment::TemplateContext,
        options: &crate::preparation::PreparationOptions,
        cancellation: CancellationToken,
    ) -> Result<(NatsClient, NatsInbox), String> {
        if definition.security.is_some() {
            let reader = self
                .0
                .artifacts
                .as_deref()
                .ok_or("NATS TLS artifact reader is unavailable")?;
            let prepared = tokio::select! {
                biased;
                _ = self.0.stop.cancelled() => return Err("NATS application service is closed".into()),
                _ = cancellation.cancelled() => return Err("NATS connection preparation cancelled".into()),
                result = super::prepare_secure_connection(definition, &self.0.credentials, context, options, reader) => result?,
            };
            self.connect_prepared(prepared, cancellation)
                .await
                .map_err(|error| error.to_string())
        } else {
            let config = super::prepare_connection(definition, context)?;
            self.connect(config, cancellation)
                .await
                .map_err(|error| error.to_string())
        }
    }

    pub async fn connect(
        &self,
        config: NatsConfig,
        cancellation: CancellationToken,
    ) -> Result<(NatsClient, NatsInbox), NatsError> {
        if config.security.is_some() {
            return Err(NatsError::Invalid(
                "Secure NATS connections require scoped application preparation",
            ));
        }
        self.connect_guarded(config, cancellation, CancellationToken::new())
            .await
    }

    pub async fn connect_prepared(
        &self,
        prepared: super::PreparedNatsConnection,
        cancellation: CancellationToken,
    ) -> Result<(NatsClient, NatsInbox), NatsError> {
        self.connect_guarded(prepared.config, cancellation, prepared.authorization)
            .await
    }

    async fn connect_guarded(
        &self,
        config: NatsConfig,
        cancellation: CancellationToken,
        authorization: CancellationToken,
    ) -> Result<(NatsClient, NatsInbox), NatsError> {
        config.validate()?;
        if authorization.is_cancelled() {
            return Err(NatsError::Authentication);
        }
        // Registration and shutdown share this lock; no late task can outlive the shutdown wait.
        let admission = {
            let mut sessions = self
                .0
                .sessions
                .lock()
                .map_err(|_| NatsError::CleanupUnconfirmed)?;
            if self.0.stop.is_cancelled() {
                return Err(NatsError::Closed);
            }
            sessions.retain(|session| !matches!(*session.state().borrow(), NatsState::Closed(_)));
            if sessions.len() >= MAX_NATS_SESSIONS || self.0.tasks.len() >= MAX_NATS_SESSIONS {
                return Err(NatsError::Busy);
            }
            self.0.tasks.token()
        };
        let attempt = cancellation.child_token();
        let guard = attempt.clone().drop_guard();
        let (send, receive) = oneshot::channel();
        let owner = self.clone();
        tokio::spawn(async move {
            // This token outlives a dropped caller future, including an unfinished connect.
            let _admission = admission;
            let result = owner.connect_owned(config, attempt, authorization).await;
            let _ = send.send(result);
        });
        let result = receive.await.map_err(|_| NatsError::CleanupUnconfirmed)?;
        guard.disarm();
        result
    }

    async fn connect_owned(
        &self,
        config: NatsConfig,
        attempt: CancellationToken,
        authorization: CancellationToken,
    ) -> Result<(NatsClient, NatsInbox), NatsError> {
        let connect = self.0.connector.connect(config, attempt.clone());
        tokio::pin!(connect);
        let result = tokio::select! {
            biased;
            _ = authorization.cancelled() => { attempt.cancel(); connect.await }
            _ = self.0.stop.cancelled() => { attempt.cancel(); connect.await }
            result = &mut connect => result,
        };
        let connection = result?;
        // Retain a cleanup owner even if the caller drops this future immediately after connect.
        self.0
            .sessions
            .lock()
            .map_err(|_| NatsError::CleanupUnconfirmed)?
            .push(connection.session.clone());
        let lease = self.0.stop.child_token();
        let stopped = lease.clone();
        let revoked = authorization.clone();
        let session = connection.session.clone();
        self.0.tasks.spawn(async move {
            let mut state = session.state();
            tokio::select! {
                _ = revoked.cancelled() => {},
                _ = stopped.cancelled() => {},
                _ = state.wait_for(|value| matches!(value, NatsState::Closed(_))) => {},
            }
            // Shutdown retains the session for a retry if this close cannot acknowledge cleanup.
            let _ = session.close().await;
        });
        let client = NatsClient(Arc::new(ClientInner {
            session: connection.session,
            lease,
            authorization,
            operation: AsyncMutex::new(()),
            subscriptions: Mutex::new(HashMap::new()),
        }));
        if self.0.stop.is_cancelled()
            || attempt.is_cancelled()
            || client.0.authorization.is_cancelled()
        {
            client.close().await?;
            return Err(NatsError::Cancelled);
        }
        let inbox = NatsInbox {
            receive: connection.messages,
            client: client.clone(),
        };
        Ok((client, inbox))
    }

    /// Idempotent, terminal admission fence; every admitted connect and live runtime is awaited.
    pub async fn shutdown(&self) -> Result<(), NatsError> {
        {
            let _sessions = self
                .0
                .sessions
                .lock()
                .map_err(|_| NatsError::CleanupUnconfirmed)?;
            self.0.stop.cancel();
            self.0.tasks.close();
        }
        let credential_failure = self.0.credentials.clear_all().is_err();
        self.0.tasks.wait().await;
        let sessions = self
            .0
            .sessions
            .lock()
            .map_err(|_| NatsError::CleanupUnconfirmed)?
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
            .map_err(|_| NatsError::CleanupUnconfirmed)?
            .clear();
        if credential_failure {
            Err(NatsError::CleanupUnconfirmed)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone)]
pub struct NatsClient(Arc<ClientInner>);

struct ClientInner {
    session: Arc<dyn NatsSession>,
    lease: CancellationToken,
    authorization: CancellationToken,
    operation: AsyncMutex<()>,
    subscriptions: Mutex<HashMap<String, NatsSubscription>>,
}

impl Drop for ClientInner {
    fn drop(&mut self) {
        self.lease.cancel();
    }
}

impl NatsClient {
    pub fn state(&self) -> watch::Receiver<NatsState> {
        self.0.session.state()
    }

    pub fn subscriptions(&self) -> Vec<NatsSubscription> {
        self.0
            .subscriptions
            .lock()
            .map(|rows| rows.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn accepts(&self, message: &NatsMessage) -> bool {
        if self.0.lease.is_cancelled()
            || self.0.authorization.is_cancelled()
            || *self.state().borrow() != NatsState::Connected
        {
            return false;
        }
        let Some(handle) = &message.subscription else {
            return false;
        };
        self.0
            .subscriptions
            .lock()
            .is_ok_and(|rows| rows.get(&handle.id) == Some(handle))
    }

    pub async fn execute(
        &self,
        command: NatsCommand,
        cancellation: CancellationToken,
    ) -> Result<NatsOutcome, NatsError> {
        if self.0.authorization.is_cancelled() {
            return Err(NatsError::Authentication);
        }
        command.validate()?;
        let _operation = self.0.operation.try_lock().map_err(|_| NatsError::Busy)?;
        let removed = if let NatsCommand::Unsubscribe { subscription } = &command {
            if !self
                .0
                .subscriptions
                .lock()
                .map_err(|_| NatsError::Closed)?
                .get(&subscription.id)
                .is_some_and(|current| current == subscription)
            {
                return Err(NatsError::Invalid(
                    "Subscription is not active in this client",
                ));
            }
            Some(subscription.id.clone())
        } else {
            None
        };
        let result = self.0.session.execute(command, cancellation).await;
        match &result {
            Ok(NatsOutcome::Subscribed(handle)) => {
                self.0
                    .subscriptions
                    .lock()
                    .map_err(|_| NatsError::Closed)?
                    .insert(handle.id.clone(), handle.clone());
            }
            Ok(NatsOutcome::Unsubscribed) => {
                if let Some(id) = removed {
                    self.0
                        .subscriptions
                        .lock()
                        .map_err(|_| NatsError::Closed)?
                        .remove(&id);
                }
            }
            _ => {}
        }
        result
    }

    pub async fn close(&self) -> Result<(), NatsError> {
        self.0.lease.cancel();
        self.0.session.close().await?;
        self.0
            .subscriptions
            .lock()
            .map_err(|_| NatsError::CleanupUnconfirmed)?
            .clear();
        Ok(())
    }
}

pub struct NatsInbox {
    receive: mpsc::Receiver<NatsMessage>,
    client: NatsClient,
}

impl NatsInbox {
    /// Serialize delivery admission with subscription acknowledgement and removal.
    pub async fn recv(&mut self) -> Option<NatsMessage> {
        while let Some(message) = self.receive.recv().await {
            let _operation = self.client.0.operation.lock().await;
            if self.client.accepts(&message) {
                return Some(message);
            }
        }
        None
    }
}
