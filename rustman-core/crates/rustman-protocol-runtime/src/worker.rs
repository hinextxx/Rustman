use super::{OperationTokens, PendingOperation};
use futures_util::FutureExt;
use rustman_protocol_api::*;
use std::panic::AssertUnwindSafe;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

async fn send_event(
    events: &mpsc::Sender<ProtocolEvent>,
    shutdown: &CancellationToken,
    event: ProtocolEvent,
) {
    tokio::select! { biased; _ = shutdown.cancelled() => {}, _ = events.send(event) => {} }
}

async fn error(
    events: &mpsc::Sender<ProtocolEvent>,
    shutdown: &CancellationToken,
    session_id: &SessionId,
    kind: ProtocolKind,
    failure: ProtocolError,
    affects_connection: bool,
) {
    send_event(
        events,
        shutdown,
        ProtocolEvent::Error {
            session_id: Some(session_id.clone()),
            kind: Some(kind),
            message: failure.to_string(),
            affects_connection,
            will_retry: false,
        },
    )
    .await;
}

fn worker_result(
    result: Result<Result<(), ProtocolError>, Box<dyn std::any::Any + Send>>,
) -> Result<(), ProtocolError> {
    result.unwrap_or_else(|_| Err(ProtocolError::Transport("Protocol worker failed".into())))
}

pub(super) struct SessionWorker {
    pub cleanup_tx: tokio::sync::watch::Sender<bool>,
    pub cleanup_failed: Arc<AtomicBool>,
    pub adapter: Box<dyn ProtocolAdapter>,
    pub id: SessionId,
    pub config: ProtocolConfig,
    pub commands: mpsc::Receiver<PendingOperation>,
    pub stop: CancellationToken,
    pub operations: OperationTokens,
    pub finished: Arc<AtomicBool>,
    pub cleanup_complete: Arc<AtomicBool>,
    pub events: mpsc::Sender<ProtocolEvent>,
    pub shutdown: CancellationToken,
}

pub(super) async fn run_session(worker: SessionWorker) {
    let SessionWorker {
        cleanup_tx,
        cleanup_failed,
        mut adapter,
        id,
        config,
        mut commands,
        stop,
        operations,
        finished,
        cleanup_complete,
        events,
        shutdown,
    } = worker;
    let kind = config.kind();
    let (adapter_events, mut receiver) = mpsc::channel::<ProtocolEvent>(64);
    let relay_events = events.clone();
    let relay_stop = stop.clone();
    let relay_shutdown = shutdown.clone();
    let relay = tokio::spawn(async move {
        while let Some(event) = receiver.recv().await {
            if matches!(
                event,
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Disconnected,
                    ..
                }
            ) {
                relay_stop.cancel();
                break;
            }
            let terminal = matches!(
                event,
                ProtocolEvent::Error {
                    affects_connection: true,
                    will_retry: false,
                    ..
                }
            );
            send_event(&relay_events, &relay_shutdown, event).await;
            if terminal {
                relay_stop.cancel();
                break;
            }
        }
    });

    let work = async {
        let result = worker_result(
            AssertUnwindSafe(adapter.connect(id.clone(), config, adapter_events.clone()))
                .catch_unwind()
                .await,
        );
        if let Err(failure) = result {
            error(&events, &shutdown, &id, kind, failure, true).await;
            return;
        }
        while let Some(pending) = commands.recv().await {
            let execution_id = pending.id;
            let mut outcome =
                execute_operation(&mut *adapter, &id, pending, &events, &shutdown).await;
            // Keep admission tracked until terminal delivery owns capacity. A stop
            // during backpressure must still finish this execution in cleanup.
            let permit = tokio::select! {
                biased;
                _ = shutdown.cancelled() => return,
                permit = events.reserve() => match permit { Ok(permit) => permit, Err(_) => return },
            };
            if let Ok(mut tokens) = operations.lock() {
                if tokens
                    .remove(&execution_id)
                    .is_some_and(|token| token.is_cancelled())
                {
                    outcome = ExecutionOutcome::Canceled;
                }
            }
            permit.send(ProtocolEvent::ExecutionFinished {
                session_id: id.clone(),
                kind,
                execution_id,
                outcome,
            });
        }
    };
    tokio::select! { biased; _ = shutdown.cancelled() => {}, _ = events.closed() => {}, _ = stop.cancelled() => {}, _ = work => {} }
    // Natural failure must close admission just like an explicit disconnect.
    stop.cancel();

    // Cleanup has its own deadline and cannot be held hostage by a full payload queue.
    let cleanup_result = tokio::time::timeout(
        Duration::from_secs(3),
        AssertUnwindSafe(adapter.shutdown(adapter_events)).catch_unwind(),
    )
    .await;
    drop(adapter);
    relay.abort();
    let _ = relay.await;
    if !matches!(cleanup_result, Ok(Ok(Ok(())))) {
        cleanup_failed.store(true, Ordering::Release);
    }
    let interrupted = operations
        .lock()
        .map(|mut tokens| tokens.drain().map(|(id, _)| id).collect::<Vec<_>>())
        .unwrap_or_default();
    cleanup_complete.store(true, Ordering::Release);
    cleanup_tx.send_replace(true);
    // Resource cleanup precedes bounded terminal delivery, even with a full queue.
    // A closed subscriber or global shutdown cannot receive per-execution results.
    for execution_id in interrupted {
        send_event(
            &events,
            &shutdown,
            ProtocolEvent::ExecutionFinished {
                session_id: id.clone(),
                kind,
                execution_id,
                outcome: ExecutionOutcome::Canceled,
            },
        )
        .await;
    }
    send_event(
        &events,
        &shutdown,
        ProtocolEvent::ConnectionStateChanged {
            session_id: id.clone(),
            kind,
            state: ConnectionState::Disconnecting,
        },
    )
    .await;
    let permit = tokio::select! {
        biased;
        _ = shutdown.cancelled() => None,
        permit = events.reserve() => permit.ok(),
    };
    // Release admission only after terminal delivery owns queue capacity, before publishing it.
    finished.store(true, Ordering::Release);
    if let Some(permit) = permit {
        permit.send(ProtocolEvent::ConnectionStateChanged {
            session_id: id,
            kind,
            state: ConnectionState::Disconnected,
        });
    }
}

async fn execute_operation(
    adapter: &mut dyn ProtocolAdapter,
    id: &SessionId,
    pending: PendingOperation,
    events: &mpsc::Sender<ProtocolEvent>,
    shutdown: &CancellationToken,
) -> ExecutionOutcome {
    let PendingOperation {
        id: execution_id,
        operation,
        cancellation,
    } = pending;
    if cancellation.is_cancelled() {
        return ExecutionOutcome::Canceled;
    }
    let (sender, mut receiver) = mpsc::channel(64);
    let result = {
        let work = AssertUnwindSafe(adapter.execute(id, operation, sender)).catch_unwind();
        tokio::pin!(work);
        loop {
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => return ExecutionOutcome::Canceled,
                event = receiver.recv(), if !receiver.is_closed() || !receiver.is_empty() => {
                    if let Some(event) = event {
                        tokio::select! {
                            biased;
                            _ = cancellation.cancelled() => return ExecutionOutcome::Canceled,
                            _ = send_event(events, shutdown, ProtocolEvent::ExecutionEvent {
                                execution_id, event: Box::new(event),
                            }) => {}
                        }
                    }
                }
                result = &mut work => break worker_result(result),
            }
        }
    };
    // execute owns all operation producers, so its return closes this bounded stream.
    while let Ok(event) = receiver.try_recv() {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => return ExecutionOutcome::Canceled,
            _ = send_event(events, shutdown, ProtocolEvent::ExecutionEvent {
                execution_id, event: Box::new(event),
            }) => {}
        }
    }
    match result {
        Ok(()) => ExecutionOutcome::Completed,
        Err(error) => ExecutionOutcome::Failed(error.user_message()),
    }
}
