//! Bounded per-session workers. Slow adapter calls never own the command admission path.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use async_trait::async_trait;
use rustman_protocol_api::*;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

mod worker;
use worker::{run_session, SessionWorker};

pub struct AdapterRegistration {
    kind: ProtocolKind,
    create: Box<dyn Fn() -> Box<dyn ProtocolAdapter> + Send + Sync>,
}

impl AdapterRegistration {
    pub fn of<A: ProtocolAdapter + Default + 'static>() -> Self {
        Self {
            kind: A::default().kind(),
            create: Box::new(|| Box::new(A::default())),
        }
    }

    pub fn of_factory<A, F>(create: F) -> Self
    where
        A: ProtocolAdapter + 'static,
        F: Fn() -> A + Send + Sync + 'static,
    {
        let kind = create().kind();
        Self {
            kind,
            create: Box::new(move || Box::new(create())),
        }
    }
}

#[derive(Clone, Copy)]
pub struct RuntimeLimits {
    pub sessions: NonZeroUsize,
    pub commands_per_session: NonZeroUsize,
    pub events: NonZeroUsize,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            sessions: NonZeroUsize::new(32).unwrap(),
            commands_per_session: NonZeroUsize::new(32).unwrap(),
            events: NonZeroUsize::new(512).unwrap(),
        }
    }
}

struct Worker {
    cleanup: tokio::sync::watch::Receiver<bool>,
    commands: mpsc::Sender<PendingOperation>,
    stop: CancellationToken,
    operations: OperationTokens,
    finished: Arc<AtomicBool>,
    cleanup_complete: Arc<AtomicBool>,
}

type OperationTokens = Arc<Mutex<HashMap<ExecutionId, CancellationToken>>>;

struct PendingOperation {
    id: ExecutionId,
    operation: ProtocolOperation,
    cancellation: CancellationToken,
}

struct Runtime {
    cleanup_failed: Arc<AtomicBool>,
    adapters: HashMap<ProtocolKind, AdapterRegistration>,
    workers: Mutex<HashMap<SessionId, Worker>>,
    events: mpsc::Sender<ProtocolEvent>,
    shutdown: CancellationToken,
    limits: RuntimeLimits,
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

#[derive(Clone)]
pub struct ProtocolRuntimeHandle(Arc<Runtime>);

impl ProtocolRuntimeHandle {
    fn adapter(&self, kind: ProtocolKind) -> Result<Box<dyn ProtocolAdapter>, ProtocolError> {
        self.0
            .adapters
            .get(&kind)
            .map(|entry| (entry.create)())
            .ok_or(ProtocolError::UnsupportedProtocol(kind.label()))
    }

    pub fn send(&self, command: ProtocolCommand) -> Result<(), ProtocolError> {
        <Self as ProtocolCommandPort>::send(self, command)
    }
}

#[async_trait]
impl ProtocolCommandPort for ProtocolRuntimeHandle {
    async fn shutdown(&self) -> Result<(), ProtocolError> {
        let cleanup = {
            let workers = self.0.workers.lock().map_err(|_| ProtocolError::RuntimeUnavailable)?;
            self.0.shutdown.cancel();
            workers.values().map(|worker| worker.cleanup.clone()).collect::<Vec<_>>()
        };
        for mut receipt in cleanup {
            receipt.wait_for(|complete| *complete).await.map_err(|_| ProtocolError::RuntimeUnavailable)?;
        }
        if self.0.cleanup_failed.load(Ordering::Acquire) {
            Err(ProtocolError::Transport("A protocol adapter did not acknowledge clean shutdown".into()))
        } else {
            Ok(())
        }
    }
    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        self.adapter(config.kind())?.validate_config(config)
    }

    fn validate_operation(&self, operation: &ProtocolOperation) -> Result<(), ProtocolError> {
        self.adapter(operation.kind())?
            .validate_operation(operation)
    }

    fn send(&self, command: ProtocolCommand) -> Result<(), ProtocolError> {
        if self.0.shutdown.is_cancelled() || self.0.events.is_closed() {
            return Err(ProtocolError::RuntimeUnavailable);
        }
        if matches!(command, ProtocolCommand::Shutdown) {
            self.0.shutdown.cancel();
            return Ok(());
        }
        let mut workers = self
            .0
            .workers
            .lock()
            .map_err(|_| ProtocolError::RuntimeUnavailable)?;
        if self.0.shutdown.is_cancelled() { return Err(ProtocolError::RuntimeUnavailable); }
        workers.retain(|_, worker| !worker.finished.load(Ordering::Acquire));
        match command {
            ProtocolCommand::Connect { session_id, config } => {
                if workers.contains_key(&session_id) {
                    return Err(ProtocolError::SessionAlreadyExists(
                        session_id.as_str().into(),
                    ));
                }
                if workers.len() >= self.0.limits.sessions.get() {
                    return Err(ProtocolError::RuntimeBusy);
                }
                let adapter = self.adapter(config.kind())?;
                adapter.validate_config(&config)?;
                let (commands, receiver) = mpsc::channel(self.0.limits.commands_per_session.get());
                let stop = CancellationToken::new();
                let operations = OperationTokens::default();
                let finished = Arc::new(AtomicBool::new(false));
                let cleanup_complete = Arc::new(AtomicBool::new(false));
                let (cleanup_tx, cleanup) = tokio::sync::watch::channel(false);
                workers.insert(
                    session_id.clone(),
                    Worker {
                        cleanup,
                        commands,
                        stop: stop.clone(),
                        operations: operations.clone(),
                        finished: finished.clone(),
                        cleanup_complete: cleanup_complete.clone(),
                    },
                );
                tokio::spawn(run_session(SessionWorker {
                    cleanup_tx,
                    cleanup_failed: self.0.cleanup_failed.clone(),
                    adapter,
                    id: session_id,
                    config,
                    commands: receiver,
                    stop,
                    operations,
                    finished,
                    cleanup_complete,
                    events: self.0.events.clone(),
                    shutdown: self.0.shutdown.clone(),
                }));
                Ok(())
            }
            ProtocolCommand::Disconnect { session_id } => {
                workers
                    .get(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.as_str().into()))?
                    .stop
                    .cancel();
                Ok(())
            }
            ProtocolCommand::CancelOperation {
                session_id,
                execution_id,
            } => {
                let worker = workers
                    .get(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.as_str().into()))?;
                let operations = worker
                    .operations
                    .lock()
                    .map_err(|_| ProtocolError::RuntimeUnavailable)?;
                let token = operations.get(&execution_id).ok_or_else(|| {
                    ProtocolError::InvalidConfiguration("Execution has already finished".into())
                })?;
                token.cancel();
                Ok(())
            }
            ProtocolCommand::Execute {
                session_id,
                execution_id,
                operation,
            } => {
                let worker = workers
                    .get(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.as_str().into()))?;
                let mut operations = worker
                    .operations
                    .lock()
                    .map_err(|_| ProtocolError::RuntimeUnavailable)?;
                // Check under the same lock used by the cleanup drain. An admitted
                // operation either enters that drain or observes closed admission.
                if worker.stop.is_cancelled() || worker.cleanup_complete.load(Ordering::Acquire) {
                    return Err(ProtocolError::SessionNotFound(session_id.as_str().into()));
                }
                if operations.contains_key(&execution_id) {
                    return Err(ProtocolError::InvalidConfiguration(
                        "Execution is already admitted".into(),
                    ));
                }
                let cancellation = worker.stop.child_token();
                operations.insert(execution_id, cancellation.clone());
                let result = worker
                    .commands
                    .try_send(PendingOperation {
                        id: execution_id,
                        operation,
                        cancellation,
                    })
                    .map_err(|error| match error {
                        mpsc::error::TrySendError::Full(_) => ProtocolError::RuntimeBusy,
                        mpsc::error::TrySendError::Closed(_) => ProtocolError::RuntimeUnavailable,
                    });
                if result.is_err() {
                    operations.remove(&execution_id);
                }
                result
            }
            ProtocolCommand::Shutdown => unreachable!(),
        }
    }
}

pub struct ProtocolEventStream {
    receiver: mpsc::Receiver<ProtocolEvent>,
    shutdown: CancellationToken,
}

impl ProtocolEventStream {
    pub async fn recv(&mut self) -> Option<ProtocolEvent> {
        tokio::select! {
            biased;
            _ = self.shutdown.cancelled() => { self.receiver.close(); self.receiver.recv().await }
            event = self.receiver.recv() => event,
        }
    }
}

#[async_trait]
impl ProtocolEventSource for ProtocolEventStream {
    async fn recv(&mut self) -> Option<ProtocolEvent> {
        self.recv().await
    }
}

impl Drop for ProtocolEventStream {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

pub fn spawn_protocol_runtime(
    adapters: Vec<AdapterRegistration>,
) -> (ProtocolRuntimeHandle, ProtocolEventStream) {
    spawn_with_limits(adapters, RuntimeLimits::default())
}

pub fn spawn_with_limits(
    adapters: Vec<AdapterRegistration>,
    limits: RuntimeLimits,
) -> (ProtocolRuntimeHandle, ProtocolEventStream) {
    let (events, receiver) = mpsc::channel(limits.events.get());
    let shutdown = CancellationToken::new();
    let runtime = Runtime {
        cleanup_failed: Arc::new(AtomicBool::new(false)),
        adapters: adapters
            .into_iter()
            .map(|entry| (entry.kind, entry))
            .collect(),
        workers: Mutex::new(HashMap::new()),
        events,
        shutdown: shutdown.clone(),
        limits,
    };
    (
        ProtocolRuntimeHandle(Arc::new(runtime)),
        ProtocolEventStream { receiver, shutdown },
    )
}
