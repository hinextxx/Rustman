//! Session intent and projections. Transport clients and scheduling remain behind ports.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};

use rustman_domain::SessionId as NativeSessionId;
use rustman_protocol_api::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub id: SessionId,
    pub kind: ProtocolKind,
    pub state: ConnectionState,
    pub execution: Option<NetworkExecutionSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkExecutionSnapshot {
    pub id: ExecutionId,
    pub state: NetworkExecutionState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkExecutionState {
    Running,
    Canceling,
    Finished(ExecutionOutcome),
    Interrupted,
}

impl NetworkExecutionState {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Running | Self::Canceling)
    }
}

impl SessionSnapshot {
    fn interrupt_execution(&mut self) {
        if let Some(execution) = &mut self.execution {
            if execution.state.is_active() {
                execution.state = NetworkExecutionState::Interrupted;
            }
        }
    }
}

struct Session {
    transport_id: SessionId,
    snapshot: SessionSnapshot,
    last_reported_state: Option<ConnectionState>,
}

#[derive(Default)]
struct State {
    sessions: HashMap<SessionId, Session>,
    shutdown: bool,
}

impl State {
    fn stop(&mut self) {
        self.shutdown = true;
        for entry in self.sessions.values_mut() {
            entry.snapshot.state = ConnectionState::Disconnected;
            entry.snapshot.interrupt_execution();
        }
    }
}

struct Shared {
    port: Box<dyn ProtocolCommandPort>,
    state: Mutex<State>,
    capacity: NonZeroUsize,
}

#[derive(Clone)]
pub struct NetworkSessions(Arc<Shared>);

pub struct NetworkSessionEvents {
    shared: Arc<Shared>,
    source: Box<dyn ProtocolEventSource>,
}

pub fn network_sessions(
    port: impl ProtocolCommandPort + 'static,
    source: impl ProtocolEventSource + 'static,
) -> (NetworkSessions, NetworkSessionEvents) {
    network_sessions_with_capacity(port, source, NonZeroUsize::new(32).unwrap())
}

pub fn network_sessions_with_capacity(
    port: impl ProtocolCommandPort + 'static,
    source: impl ProtocolEventSource + 'static,
    capacity: NonZeroUsize,
) -> (NetworkSessions, NetworkSessionEvents) {
    let shared = Arc::new(Shared {
        port: Box::new(port),
        state: Mutex::new(State::default()),
        capacity,
    });
    (
        NetworkSessions(shared.clone()),
        NetworkSessionEvents {
            shared,
            source: Box::new(source),
        },
    )
}

impl NetworkSessions {
    pub async fn shutdown(&self) -> Result<(), ProtocolError> {
        self.0.state.lock().map_err(|_| ProtocolError::RuntimeUnavailable)?.stop();
        self.0.port.shutdown().await
    }
    pub fn cancel_current_execution(&self, id: &SessionId) -> Result<(), ProtocolError> {
        let execution_id = self
            .snapshot(id)
            .and_then(|snapshot| snapshot.execution)
            .filter(|execution| execution.state.is_active())
            .map(|execution| execution.id)
            .ok_or_else(|| {
                ProtocolError::InvalidConfiguration("No execution is currently running".into())
            })?;
        self.send(ProtocolCommand::CancelOperation {
            session_id: id.clone(),
            execution_id,
        })
    }

    pub fn snapshot(&self, id: &SessionId) -> Option<SessionSnapshot> {
        self.0
            .state
            .lock()
            .ok()?
            .sessions
            .get(id)
            .map(|entry| entry.snapshot.clone())
    }

    pub fn send(&self, command: ProtocolCommand) -> Result<(), ProtocolError> {
        let mut state = self
            .0
            .state
            .lock()
            .map_err(|_| ProtocolError::RuntimeUnavailable)?;
        if state.shutdown {
            return Err(ProtocolError::RuntimeUnavailable);
        }
        match command {
            ProtocolCommand::Connect { session_id, config } => {
                self.0.port.validate_config(&config)?;
                if let Some(entry) = state.sessions.get(&session_id) {
                    if entry.snapshot.state != ConnectionState::Disconnected {
                        return Err(ProtocolError::SessionAlreadyExists(
                            session_id.as_str().into(),
                        ));
                    }
                    // A naturally closed transport may still own a worker until explicitly released.
                    match self.0.port.send(ProtocolCommand::Disconnect {
                        session_id: entry.transport_id.clone(),
                    }) {
                        Ok(()) | Err(ProtocolError::SessionNotFound(_)) => {}
                        Err(error) => return Err(error),
                    }
                }
                let removable = state
                    .sessions
                    .iter()
                    .find(|(_, entry)| entry.snapshot.state == ConnectionState::Disconnected)
                    .map(|(id, _)| id.clone());
                if !state.sessions.contains_key(&session_id)
                    && state.sessions.len() >= self.0.capacity.get()
                    && removable.is_none()
                {
                    return Err(ProtocolError::RuntimeBusy);
                }
                let kind = config.kind();
                let transport_id = SessionId::new(NativeSessionId::new().to_string())?;
                self.0.port.send(ProtocolCommand::Connect {
                    session_id: transport_id.clone(),
                    config,
                })?;
                if !state.sessions.contains_key(&session_id)
                    && state.sessions.len() >= self.0.capacity.get()
                {
                    if let Some(id) = removable {
                        state.sessions.remove(&id);
                    }
                }
                state.sessions.insert(
                    session_id.clone(),
                    Session {
                        transport_id,
                        last_reported_state: None,
                        snapshot: SessionSnapshot {
                            id: session_id,
                            kind,
                            state: ConnectionState::Connecting,
                            execution: None,
                        },
                    },
                );
                Ok(())
            }
            ProtocolCommand::Disconnect { session_id } => {
                let entry = state
                    .sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.as_str().into()))?;
                if matches!(
                    entry.snapshot.state,
                    ConnectionState::Disconnected | ConnectionState::Disconnecting
                ) {
                    return Ok(());
                }
                self.0.port.send(ProtocolCommand::Disconnect {
                    session_id: entry.transport_id.clone(),
                })?;
                entry.snapshot.state = ConnectionState::Disconnecting;
                Ok(())
            }
            ProtocolCommand::Execute {
                session_id,
                execution_id,
                operation,
            } => {
                let entry = state
                    .sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.as_str().into()))?;
                if operation.kind() != entry.snapshot.kind {
                    return Err(ProtocolError::InvalidConfiguration(format!(
                        "{} session does not support {} operations",
                        entry.snapshot.kind.label(),
                        operation.kind().label()
                    )));
                }
                if entry.snapshot.state != ConnectionState::Connected {
                    return Err(ProtocolError::InvalidConfiguration(
                        "Session is not connected".into(),
                    ));
                }
                self.0.port.validate_operation(&operation)?;
                if entry.snapshot.execution.as_ref().is_some_and(|execution| {
                    execution.id == execution_id
                        || (entry.snapshot.kind == ProtocolKind::Graphql
                            && execution.state.is_active())
                }) {
                    return Err(ProtocolError::InvalidConfiguration(
                        "An execution is already active or this execution ID was already used"
                            .into(),
                    ));
                }
                self.0.port.send(ProtocolCommand::Execute {
                    session_id: entry.transport_id.clone(),
                    execution_id,
                    operation,
                })?;
                entry.snapshot.execution = Some(NetworkExecutionSnapshot {
                    id: execution_id,
                    state: NetworkExecutionState::Running,
                });
                Ok(())
            }
            ProtocolCommand::CancelOperation {
                session_id,
                execution_id,
            } => {
                let entry = state
                    .sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| ProtocolError::SessionNotFound(session_id.as_str().into()))?;
                if entry.snapshot.state != ConnectionState::Connected {
                    return Err(ProtocolError::InvalidConfiguration(
                        "Session is not connected".into(),
                    ));
                }
                let execution = entry
                    .snapshot
                    .execution
                    .as_mut()
                    .filter(|execution| execution.id == execution_id)
                    .ok_or_else(|| {
                        ProtocolError::InvalidConfiguration("Execution is no longer current".into())
                    })?;
                if !execution.state.is_active() {
                    return Ok(());
                }
                self.0.port.send(ProtocolCommand::CancelOperation {
                    session_id: entry.transport_id.clone(),
                    execution_id,
                })?;
                execution.state = NetworkExecutionState::Canceling;
                Ok(())
            }
            ProtocolCommand::Shutdown => {
                self.0.port.send(ProtocolCommand::Shutdown)?;
                state.stop();
                Ok(())
            }
        }
    }
}

impl NetworkSessionEvents {
    pub async fn recv(&mut self) -> Option<ProtocolEvent> {
        while let Some(event) = self.source.recv().await {
            if let Some(event) = project_event(&self.shared, event) {
                return Some(event);
            }
        }
        if let Ok(mut state) = self.shared.state.lock() {
            state.stop();
        }
        None
    }
}

impl Drop for NetworkSessionEvents {
    fn drop(&mut self) {
        let _ = self.shared.port.send(ProtocolCommand::Shutdown);
        if let Ok(mut state) = self.shared.state.lock() {
            state.stop();
        }
    }
}

fn project_event(shared: &Shared, mut event: ProtocolEvent) -> Option<ProtocolEvent> {
    let Some(transport_id) = event.session_id_mut().cloned() else {
        return Some(event);
    };
    let mut state = shared.state.lock().ok()?;
    let entry = state
        .sessions
        .values_mut()
        .find(|entry| entry.transport_id == transport_id)?;
    if entry.snapshot.state == ConnectionState::Disconnected {
        return None;
    }
    if entry.snapshot.state == ConnectionState::Disconnecting
        && !matches!(
            event,
            ProtocolEvent::ConnectionStateChanged {
                state: ConnectionState::Disconnecting | ConnectionState::Disconnected,
                ..
            } | ProtocolEvent::ExecutionFinished { .. }
        )
    {
        return None;
    }
    if let Some(id) = event.execution_id() {
        let current = entry
            .snapshot
            .execution
            .as_mut()
            .filter(|execution| execution.id == id);
        if let Some(execution) = current {
            if !execution.state.is_active() {
                return None;
            }
            if let ProtocolEvent::ExecutionFinished { outcome, .. } = &event {
                execution.state = NetworkExecutionState::Finished(outcome.clone());
            } else if execution.state == NetworkExecutionState::Canceling {
                return None;
            }
        } else if entry.snapshot.kind == ProtocolKind::Graphql {
            return None;
        }
    }
    match &event {
        ProtocolEvent::ConnectionStateChanged { state, .. } => {
            // Command admission updates the snapshot optimistically, not the event stream.
            if entry.last_reported_state == Some(*state) {
                return None;
            }
            entry.last_reported_state = Some(*state);
            entry.snapshot.state = *state;
            if *state == ConnectionState::Disconnected {
                entry.snapshot.interrupt_execution();
            }
        }
        ProtocolEvent::Error {
            affects_connection: true,
            will_retry: true,
            ..
        } => {
            entry.snapshot.state = ConnectionState::Reconnecting;
            entry.last_reported_state = None;
        }
        // Preserve the final Disconnected event after a fatal error so the GUI gets terminal feedback.
        ProtocolEvent::Error {
            affects_connection: true,
            will_retry: false,
            ..
        } => {
            entry.snapshot.state = ConnectionState::Disconnecting;
            entry.last_reported_state = None;
        }
        _ => {}
    }
    *event.session_id_mut()? = entry.snapshot.id.clone();
    Some(event)
}
