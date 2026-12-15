//! Bounded listener ownership. Dropping a wait never drops the listener owner.
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch, Mutex as AsyncMutex},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

pub const MAX_SCOPES: usize = 4;
pub const MAX_EVENTS: usize = 256;
pub const MAX_BYTES: usize = 1024 * 1024;
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
#[error("Listener scope: {self:?}")]
pub enum ScopeFault {
    Canceled,
    TimedOut,
    Ended,
    Overflow,
    InvalidEvent,
    Transport,
    Unavailable,
    Duplicate,
    LimitExceeded,
}

/// Bodies never enter reports or Debug output.
pub struct ScopeEvent {
    pub topic: Option<String>,
    pub body: Vec<u8>,
    pub retained: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cleanup {
    Acknowledged,
    Unacknowledged,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeCleanup {
    pub iteration: u16,
    pub dataset_row: Option<u16>,
    pub scope: String,
    pub outcome: Cleanup,
}

pub struct ListenerExit {
    pub fault: Option<ScopeFault>,
    pub cleanup: Cleanup,
}

#[async_trait::async_trait]
pub trait ListenerDriver: Send {
    /// Signal ready only after the protocol acknowledges the subscription/handshake.
    /// Cancellation must still shut down the owned runtime and report its outcome.
    async fn run(self: Box<Self>, sink: ScopeSink, cancellation: CancellationToken)
        -> ListenerExit;
}

#[derive(Clone, Copy)]
struct State {
    ready: bool,
    fault: Option<ScopeFault>,
    events: usize,
    bytes: usize,
}

#[derive(Clone)]
pub struct ScopeSink {
    events: mpsc::Sender<ScopeEvent>,
    state: watch::Sender<State>,
    cancellation: CancellationToken,
}
impl ScopeSink {
    pub fn ready(&self) {
        self.state.send_modify(|s| s.ready = true);
    }
    pub fn emit(&self, event: ScopeEvent) -> Result<(), ScopeFault> {
        if self.cancellation.is_cancelled() {
            return Err(ScopeFault::Canceled);
        }
        let mut outcome = Ok(());
        self.state.send_modify(|state| {
            if let Some(fault) = state.fault {
                outcome = Err(fault);
                return;
            }
            let bytes = event
                .body
                .len()
                .saturating_add(event.topic.as_ref().map_or(0, String::len));
            if !state.ready {
                outcome = Err(ScopeFault::InvalidEvent);
            } else if state.events >= MAX_EVENTS || bytes > MAX_BYTES.saturating_sub(state.bytes) {
                outcome = Err(ScopeFault::Overflow);
            } else {
                state.events += 1;
                state.bytes += bytes;
                if self.events.try_send(event).is_err() {
                    outcome = Err(ScopeFault::Overflow);
                }
            }
            if let Err(fault) = outcome {
                state.fault = Some(fault);
            }
        });
        if outcome.is_err() {
            self.cancellation.cancel();
        }
        outcome
    }
    fn fail(&self, fault: ScopeFault) {
        self.state.send_modify(|s| {
            if s.fault.is_none() {
                s.fault = Some(fault);
            }
        });
        self.cancellation.cancel();
    }
}

pub struct ScopeHandle {
    state: watch::Receiver<State>,
    receiver: AsyncMutex<mpsc::Receiver<ScopeEvent>>,
    cancellation: CancellationToken,
    owner: AsyncMutex<Owner>,
}
struct Owner {
    task: Option<JoinHandle<ListenerExit>>,
    cleanup: Option<Cleanup>,
}
impl ScopeHandle {
    pub async fn wait_ready(&self, cancel: &CancellationToken) -> Result<(), ScopeFault> {
        let mut state = self.state.clone();
        loop {
            let current = *state.borrow_and_update();
            if let Some(fault) = current.fault {
                return Err(fault);
            }
            if cancel.is_cancelled() {
                return Err(ScopeFault::Canceled);
            }
            if current.ready {
                return Ok(());
            }
            tokio::select! { biased;
                () = cancel.cancelled() => return Err(ScopeFault::Canceled),
                changed = state.changed() => { changed.map_err(|_| ScopeFault::Ended)?; }
            }
        }
    }

    pub async fn next(&self, cancel: &CancellationToken) -> Result<ScopeEvent, ScopeFault> {
        let mut receiver = tokio::select! { biased;
            () = cancel.cancelled() => return Err(ScopeFault::Canceled),
            receiver = self.receiver.lock() => receiver,
        };
        let mut state = self.state.clone();
        loop {
            let current = *state.borrow_and_update();
            if let Some(fault) = current.fault {
                return Err(fault);
            }
            tokio::select! { biased;
                () = cancel.cancelled() => return Err(ScopeFault::Canceled),
                changed = state.changed() => { changed.map_err(|_| ScopeFault::Ended)?; }
                event = receiver.recv() => {
                    if let Some(fault) = state.borrow().fault { return Err(fault); }
                    return event.ok_or(ScopeFault::Ended);
                }
            }
        }
    }

    pub async fn close(&self) -> Cleanup {
        self.cancellation.cancel();
        // Retain the JoinHandle in the owner while awaiting. A dropped Close step
        // can then be completed by mandatory iteration cleanup.
        let mut owner = self.owner.lock().await;
        if let Some(cleanup) = owner.cleanup {
            return cleanup;
        }
        let cleanup = if let Some(task) = owner.task.as_mut() {
            match tokio::time::timeout(CLEANUP_TIMEOUT, &mut *task).await {
                Ok(Ok(exit)) => exit.cleanup,
                _ => {
                    task.abort();
                    Cleanup::Unacknowledged
                }
            }
        } else {
            Cleanup::Unacknowledged
        };
        owner.task.take();
        owner.cleanup = Some(cleanup);
        cleanup
    }
}
impl Drop for ScopeHandle {
    fn drop(&mut self) {
        self.cancellation.cancel();
        if let Some(task) = self.owner.get_mut().task.as_mut() {
            task.abort();
        }
    }
}

#[derive(Default)]
pub struct ListenerScopes {
    handles: Mutex<BTreeMap<String, Arc<ScopeHandle>>>,
}
impl Drop for ListenerScopes {
    fn drop(&mut self) {
        if let Ok(handles) = self.handles.get_mut() {
            for handle in handles.values() {
                handle.cancellation.cancel();
            }
        }
    }
}
impl ListenerScopes {
    pub fn start(
        &self,
        name: &str,
        driver: Box<dyn ListenerDriver>,
        lifetime: Duration,
    ) -> Result<Arc<ScopeHandle>, ScopeFault> {
        if rustman_domain::scenario::validate_variable_name(name).is_err()
            || !(Duration::from_millis(100)..=Duration::from_secs(300)).contains(&lifetime)
        {
            return Err(ScopeFault::InvalidEvent);
        }
        let mut handles = self.handles.lock().map_err(|_| ScopeFault::Unavailable)?;
        if handles.contains_key(name) {
            return Err(ScopeFault::Duplicate);
        }
        if handles.len() >= MAX_SCOPES {
            return Err(ScopeFault::LimitExceeded);
        }
        let (events, receiver) = mpsc::channel(MAX_EVENTS);
        let (state, observation) = watch::channel(State {
            ready: false,
            fault: None,
            events: 0,
            bytes: 0,
        });
        let cancellation = CancellationToken::new();
        let sink = ScopeSink {
            events,
            state,
            cancellation: cancellation.clone(),
        };
        let stop = cancellation.clone();
        let task = tokio::spawn(async move {
            let run = driver.run(sink.clone(), stop.clone());
            tokio::pin!(run);
            let deadline = tokio::time::sleep(lifetime);
            tokio::pin!(deadline);
            let exit = tokio::select! {
                exit = &mut run => exit,
                () = &mut deadline => {
                    sink.fail(ScopeFault::TimedOut);
                    match tokio::time::timeout(CLEANUP_TIMEOUT, &mut run).await {
                        Ok(exit) => exit,
                        Err(_) => ListenerExit { fault:Some(ScopeFault::TimedOut), cleanup:Cleanup::Unacknowledged },
                    }
                }
            };
            // An unexpected stream end cannot turn queued partial data into success.
            if let Some(fault) = exit.fault {
                sink.fail(fault);
            } else if !stop.is_cancelled() {
                sink.fail(ScopeFault::Ended);
            }
            exit
        });
        let handle = Arc::new(ScopeHandle {
            state: observation,
            receiver: AsyncMutex::new(receiver),
            cancellation,
            owner: AsyncMutex::new(Owner {
                task: Some(task),
                cleanup: None,
            }),
        });
        handles.insert(name.into(), handle.clone());
        Ok(handle)
    }
    pub fn get(&self, name: &str) -> Result<Arc<ScopeHandle>, ScopeFault> {
        self.handles
            .lock()
            .map_err(|_| ScopeFault::Unavailable)?
            .get(name)
            .cloned()
            .ok_or(ScopeFault::Unavailable)
    }
    pub async fn close_all(&self) -> Vec<(String, Cleanup)> {
        let handles: Vec<_> = match self.handles.lock() {
            Ok(handles) => handles
                .iter()
                .map(|(name, handle)| (name.clone(), handle.clone()))
                .collect(),
            Err(_) => return vec![("registry".into(), Cleanup::Unacknowledged)],
        };
        for (_, handle) in &handles {
            handle.cancellation.cancel();
        }
        let mut outcomes = Vec::with_capacity(handles.len());
        for (name, handle) in handles {
            outcomes.push((name, handle.close().await));
        }
        if let Ok(mut handles) = self.handles.lock() {
            handles.clear();
        }
        outcomes
    }
}
