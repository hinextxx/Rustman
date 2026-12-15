use rustman_application::{
    domain::{ExecutionId, RequestId},
    protocol::{
        ConnectionState, ExecutionOutcome, ProtocolCommand, ProtocolConfig, ProtocolEvent,
        ProtocolOperation, SessionId, WebSocketMessage,
    },
    sessions::{network_sessions, NetworkSessions},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(super) enum WebSocketEvent {
    SendFinished {
        request_id: RequestId,
        session_id: SessionId,
        execution_id: ExecutionId,
        outcome: ExecutionOutcome,
    },
    Connected {
        request_id: RequestId,
        session_id: SessionId,
    },
    Disconnected {
        request_id: RequestId,
        session_id: SessionId,
    },
    Message {
        request_id: RequestId,
        session_id: SessionId,
        destination: String,
        payload: Vec<u8>,
    },
    Failed {
        request_id: RequestId,
        session_id: SessionId,
        message: String,
        affects_connection: bool,
    },
}

pub(super) struct WebSocketSession {
    sessions: NetworkSessions,
    cleanup: tokio::sync::watch::Receiver<Option<Result<(), String>>>,
    session_id: SessionId,
    cancellation: CancellationToken,
    stop: CancellationToken,
}

impl WebSocketSession {
    pub(super) fn cleanup(&self) -> tokio::sync::watch::Receiver<Option<Result<(), String>>> { self.cleanup.clone() }
    pub(super) fn connect(
        request_id: RequestId,
        config: ProtocolConfig,
        tx: mpsc::Sender<WebSocketEvent>,
    ) -> Result<Self, String> {
        if !matches!(&config, ProtocolConfig::WebSocket(_)) {
            return Err("Only WebSocket configurations use this execution path".into());
        }
        let (runtime, events) = rustman_protocol_runtime::spawn_protocol_runtime(vec![
            rustman_protocol_runtime::AdapterRegistration::of::<rustman_network::WebSocketAdapter>(
            ),
        ]);
        let (sessions, mut events) = network_sessions(runtime, events);
        let session_id = SessionId::new(format!("websocket-{}", uuid::Uuid::new_v4()))
            .map_err(|error| error.user_message())?;
        sessions
            .send(ProtocolCommand::Connect {
                session_id: session_id.clone(),
                config,
            })
            .map_err(|error| error.user_message())?;
        let cancellation = CancellationToken::new();
        let stop = CancellationToken::new();
        let task_stop = stop.clone();
        let task_cancellation = cancellation.clone();
        let task_sessions = sessions.clone();
        let task_session_id = session_id.clone();
        let (complete, cleanup) = tokio::sync::watch::channel(None);
        tokio::spawn(async move {
            loop {
                let event = tokio::select! {
                    biased;
                    _ = task_cancellation.cancelled() => {
                        let _ = task_sessions.send(ProtocolCommand::Shutdown);
                        break;
                    }
                    _ = tx.closed() => break,
                    _ = task_stop.cancelled() => break,
                    event = events.recv() => event,
                };
                let Some(event) = event else { break };
                let disconnects = matches!(
                    &event,
                    ProtocolEvent::ConnectionStateChanged {
                        state: ConnectionState::Disconnected,
                        ..
                    }
                );
                let update = match event {
                    ProtocolEvent::ConnectionStateChanged {
                        state: ConnectionState::Connected,
                        ..
                    } => WebSocketEvent::Connected {
                        request_id,
                        session_id: task_session_id.clone(),
                    },
                    ProtocolEvent::ConnectionStateChanged {
                        state: ConnectionState::Disconnected,
                        ..
                    } => WebSocketEvent::Disconnected {
                        request_id,
                        session_id: task_session_id.clone(),
                    },
                    ProtocolEvent::MessageReceived {
                        destination,
                        payload,
                        ..
                    } => WebSocketEvent::Message {
                        request_id,
                        session_id: task_session_id.clone(),
                        destination,
                        payload,
                    },
                    ProtocolEvent::ExecutionFinished {
                        execution_id,
                        outcome,
                        ..
                    } => WebSocketEvent::SendFinished {
                        request_id,
                        session_id: task_session_id.clone(),
                        execution_id,
                        outcome,
                    },
                    ProtocolEvent::Error {
                        message,
                        affects_connection,
                        will_retry: false,
                        ..
                    } => WebSocketEvent::Failed {
                        request_id,
                        session_id: task_session_id.clone(),
                        message,
                        affects_connection,
                    },
                    _ => continue,
                };
                tokio::select! {
                    biased;
                    _ = task_cancellation.cancelled() => break,
                    _ = task_stop.cancelled() => break,
                    result = tx.send(update) => if result.is_err() { break; },
                }
                if disconnects {
                    break;
                }
            }
            // Stop transport ownership before waiting for terminal UI delivery.
            let result = task_sessions.shutdown().await.map_err(|error| error.to_string());
            complete.send_replace(Some(result));
            drop(events);
            if task_stop.is_cancelled() {
                tokio::select! {
                    biased;
                    _ = task_cancellation.cancelled() => {},
                    _ = tx.send(WebSocketEvent::Disconnected {
                        request_id,
                        session_id: task_session_id,
                    }) => {},
                }
            }
        });
        Ok(Self {
            cleanup,
            sessions,
            session_id,
            cancellation,
            stop,
        })
    }

    pub(super) fn id(&self) -> &SessionId {
        &self.session_id
    }

    pub(super) fn send(&self, message: WebSocketMessage) -> Result<ExecutionId, String> {
        if self.is_stopping() {
            return Err("WebSocket is disconnecting".into());
        }
        let execution_id = ExecutionId::new();
        self.sessions
            .send(ProtocolCommand::Execute {
                session_id: self.session_id.clone(),
                execution_id,
                operation: ProtocolOperation::WebSocketSend { message },
            })
            .map_err(|error| error.user_message())?;
        Ok(execution_id)
    }

    pub(super) fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    pub(super) fn stop_token(&self) -> CancellationToken {
        self.stop.clone()
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.stop.is_cancelled()
    }

    pub(super) fn stop(self) {
        drop(self);
    }
}

impl Drop for WebSocketSession {
    fn drop(&mut self) {
        self.cancellation.cancel();
        let _ = self.sessions.send(ProtocolCommand::Shutdown);
    }
}
