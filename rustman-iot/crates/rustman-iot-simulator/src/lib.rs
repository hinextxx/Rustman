pub mod simulation;

use std::collections::VecDeque;
use std::future::Future;
use std::net::SocketAddr;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::Duration;

use rustman_iot_api::{ProtocolId, SimulatorEvent};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub const DEFAULT_SIMULATOR_EVENT_CAPACITY: usize = 512;
const MAX_EVENT_RAW_BYTES: usize = 4_096;
const MAX_EVENT_VALUE_ITEMS: usize = 256;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimulatorDescriptor {
    pub id: String,
    pub protocol: ProtocolId,
    pub address: SocketAddr,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct FaultProfile {
    #[serde(default)]
    pub response_delay_ms: u64,
    #[serde(default)]
    pub reject_every: Option<NonZeroU64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FaultAction {
    Continue,
    Delay(Duration),
    Reject,
}

#[derive(Clone, Debug)]
pub struct FaultController {
    profile: FaultProfile,
    sequence: Arc<std::sync::atomic::AtomicU64>,
}

impl FaultController {
    pub fn new(profile: FaultProfile) -> Self {
        Self {
            profile,
            sequence: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    pub fn next_action(&self) -> FaultAction {
        let request_number = self
            .sequence
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        if self
            .profile
            .reject_every
            .is_some_and(|interval| request_number.is_multiple_of(interval.get()))
        {
            return FaultAction::Reject;
        }
        if self.profile.response_delay_ms > 0 {
            return FaultAction::Delay(Duration::from_millis(self.profile.response_delay_ms));
        }
        FaultAction::Continue
    }
}

#[derive(Debug, Error)]
pub enum SimulatorError {
    #[error("simulator task failed: {0}")]
    Task(String),
}

#[derive(Clone)]
pub struct SimulatorEventLog {
    inner: Arc<SimulatorEventLogInner>,
}

struct SimulatorEventLogInner {
    capacity: usize,
    next_sequence: std::sync::atomic::AtomicU64,
    events: std::sync::Mutex<VecDeque<SimulatorEvent>>,
}

impl SimulatorEventLog {
    /// Creates a bounded, cursor-readable event log for one simulator.
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::new(SimulatorEventLogInner {
                capacity: capacity.max(1),
                next_sequence: std::sync::atomic::AtomicU64::new(1),
                events: std::sync::Mutex::new(VecDeque::with_capacity(capacity.max(1))),
            }),
        }
    }

    /// Records an event after assigning its stable sequence and timestamp.
    pub fn record(&self, mut event: SimulatorEvent) {
        event.sequence = self
            .inner
            .next_sequence
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        event.timestamp_unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| {
                duration.as_millis().try_into().unwrap_or(u64::MAX)
            });
        if event.raw.len() > MAX_EVENT_RAW_BYTES {
            event.raw.truncate(MAX_EVENT_RAW_BYTES);
            event.raw_truncated = true;
        }
        event.value = event.value.map(bound_event_value);
        let Ok(mut events) = self.inner.events.lock() else {
            return;
        };
        if events.len() == self.inner.capacity {
            events.pop_front();
        }
        events.push_back(event);
    }

    /// Returns retained events after a sequence cursor without consuming them.
    pub fn events_after(&self, after_sequence: u64, limit: usize) -> Vec<SimulatorEvent> {
        let Ok(events) = self.inner.events.lock() else {
            return Vec::new();
        };
        events
            .iter()
            .filter(|event| event.sequence > after_sequence)
            .take(limit.max(1))
            .cloned()
            .collect()
    }
}

fn bound_event_value(value: rustman_iot_api::DataValue) -> rustman_iot_api::DataValue {
    use rustman_iot_api::DataValue;
    match value {
        DataValue::Bytes(mut values) => {
            values.truncate(MAX_EVENT_VALUE_ITEMS);
            DataValue::Bytes(values)
        }
        DataValue::List(values) => DataValue::List(
            values
                .into_iter()
                .take(MAX_EVENT_VALUE_ITEMS)
                .map(bound_event_value)
                .collect(),
        ),
        DataValue::Object(values) => DataValue::Object(
            values
                .into_iter()
                .take(MAX_EVENT_VALUE_ITEMS)
                .map(|(key, value)| (key, bound_event_value(value)))
                .collect(),
        ),
        DataValue::Text(mut value) => {
            if value.len() > MAX_EVENT_RAW_BYTES {
                let mut boundary = MAX_EVENT_RAW_BYTES;
                while !value.is_char_boundary(boundary) {
                    boundary -= 1;
                }
                value.truncate(boundary);
            }
            DataValue::Text(value)
        }
        value => value,
    }
}

pub struct SimulatorHandle<D = SimulatorDescriptor> {
    descriptor: D,
    cancellation: CancellationToken,
    task: Mutex<Option<JoinHandle<Result<(), SimulatorError>>>>,
}

impl<D> SimulatorHandle<D> {
    /// Spawns an already constructed simulator future.
    pub fn spawn<F>(descriptor: D, run: F) -> Self
    where
        F: Future<Output = Result<(), SimulatorError>> + Send + 'static,
    {
        Self {
            descriptor,
            cancellation: CancellationToken::new(),
            task: Mutex::new(Some(tokio::spawn(run))),
        }
    }

    /// Spawns a simulator future with a cancellation token owned by this handle.
    pub fn spawn_cancellable<F, Fut>(descriptor: D, run: F) -> Self
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = Result<(), SimulatorError>> + Send + 'static,
    {
        let cancellation = CancellationToken::new();
        let task_token = cancellation.clone();
        Self {
            descriptor,
            cancellation,
            task: Mutex::new(Some(tokio::spawn(run(task_token)))),
        }
    }

    /// Returns the simulator identity and bound endpoint.
    pub fn descriptor(&self) -> &D {
        &self.descriptor
    }

    /// Requests cancellation and waits for the simulator task to finish.
    ///
    /// # Errors
    ///
    /// Returns an error when the simulator task panics or reports a runtime failure.
    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        self.cancellation.cancel();
        if let Some(task) = self.task.lock().await.take() {
            task.await
                .map_err(|error| SimulatorError::Task(error.to_string()))??;
        }
        Ok(())
    }
}

impl<D> Drop for SimulatorHandle<D> {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}
