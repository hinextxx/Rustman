//! Bounded service-local orchestration. Adapters never receive remote write commands.
mod actor;

use rustman_iot_api::{
    simulation::{
        SimulationAction, SimulationCapabilities, SimulationControl, SimulationControlResult, SimulationPhase,
        SimulationObservation, SimulationUpdateOutcome,
        SimulationPointSnapshot, SimulationRule, SimulationSnapshot, MAX_SIMULATION_POINTS,
    },
    DataValue, SimulatorDataPoint,
};
use rustman_iot_application::simulation::Generator;
use std::{collections::HashSet, future::Future, pin::Pin, sync::Arc};
use tokio::sync::{mpsc, oneshot, watch, Mutex};
use tokio_util::sync::CancellationToken;

pub type TargetFuture<'a, T, E = String> = Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyFailure {
    /// The adapter knows that this operation finished unsuccessfully.
    Rejected(String),
    /// An admitted update may still execute; no automatic retry is safe.
    Unknown(String),
}

impl From<String> for ApplyFailure {
    fn from(error: String) -> Self { Self::Rejected(error) }
}

impl From<&str> for ApplyFailure {
    fn from(error: &str) -> Self { Self::Rejected(error.into()) }
}

/// Local model port. Dropping a future never authorizes a retry.
pub trait SimulationTarget: Send + Sync {
    /// Validate the whole immutable definition, including address aliases and overlaps.
    /// # Errors
    /// Reject unsupported encodings, rules or local mutation capabilities.
    fn validate(&self, points: &[SimulatorDataPoint]) -> Result<(), String>;
    fn capabilities(&self) -> SimulationCapabilities;
    fn apply<'a>(
        &'a self,
        point: &'a SimulatorDataPoint,
        value: DataValue,
    ) -> TargetFuture<'a, DataValue, ApplyFailure>;
    /// Read-only local observation. The host may cancel a preview to serve controls.
    fn read<'a>(&'a self, point: &'a SimulatorDataPoint) -> TargetFuture<'a, Option<SimulationObservation>>;
}

struct ControlMessage {
    command: SimulationControl,
    reply: oneshot::Sender<Result<SimulationControlResult, String>>,
}

struct PointRuntime {
    definition: SimulatorDataPoint,
    generator: Generator,
    snapshot: SimulationPointSnapshot,
}

pub struct SimulationRuntime {
    commands: mpsc::Sender<ControlMessage>,
    snapshots: watch::Receiver<SimulationSnapshot>,
    cancel: CancellationToken,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl SimulationRuntime {
    /// Spawn one worker after the server has installed the validated initial model.
    /// # Errors
    /// Reject oversized, duplicate, invalid or unsupported point definitions.
    pub fn spawn(
        points: Vec<SimulatorDataPoint>,
        target: Arc<dyn SimulationTarget>,
    ) -> Result<Self, String> {
        let points = points.into_iter().filter(|p| p.enabled).collect::<Vec<_>>();
        if points.len() > 1024
            || points
                .iter()
                .filter(|p| p.simulation != SimulationRule::Static)
                .count()
                > MAX_SIMULATION_POINTS
        {
            return Err(
                "Simulation permits 1024 visible points and 256 dynamic points per service".into(),
            );
        }
        let mut ids = HashSet::new();
        if points.iter().any(|p| p.id.is_empty() || !ids.insert(&p.id)) {
            return Err("Simulation requires unique non-empty point IDs".into());
        }
        let capabilities = target.capabilities();
        for point in &points {
            if !capabilities.supports(&point.data_type, &point.simulation) {
                return Err(format!("Unsupported simulation rule, type or interval for {}", point.id));
            }
        }
        target.validate(&points)?;
        let points = points
            .into_iter()
            .map(|definition| {
                let generator = Generator::new(
                    &definition.data_type,
                    definition.value.clone(),
                    &definition.simulation,
                    capabilities.minimum_interval_ms,
                )?;
                let snapshot = SimulationPointSnapshot {
                    point_id: definition.id.clone(),
                    phase: SimulationPhase::Ready,
                    last_applied: None,
                    observed: None,
                    applied_unix_ms: None,
                    observed_unix_ms: None,
                    observed_native: None,
                    update_outcome: None,
                    error: None,
                    skipped: 0,
                };
                Ok(PointRuntime {
                    definition,
                    generator,
                    snapshot,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let initial = SimulationSnapshot {
            instance_id: fresh_instance(),
            capabilities,
            revision: 0,
            requires_restart: false,
            points: points.iter().map(|p| p.snapshot.clone()).collect(),
        };
        let (commands, receive) = mpsc::channel(32);
        let (publish, snapshots) = watch::channel(initial.clone());
        let cancel = CancellationToken::new();
        let actor = actor::Actor::new(points, target, initial, publish, receive, cancel.clone());
        let task = tokio::spawn(actor.run());
        Ok(Self {
            commands,
            snapshots,
            cancel,
            task: Mutex::new(Some(task)),
        })
    }

    pub fn snapshot(&self) -> SimulationSnapshot {
        self.snapshots.borrow().clone()
    }

    /// Admit a fenced command without blocking on a full queue. Never retry writes.
    /// # Errors
    /// Reject stale controls, invalid transitions, shutdown and a full command queue.
    pub async fn control(
        &self,
        command: SimulationControl,
    ) -> Result<SimulationControlResult, String> {
        if self.cancel.is_cancelled() {
            return Err("Simulation is stopped".into());
        }
        let (reply, receive) = oneshot::channel();
        self.commands
            .try_send(ControlMessage { command, reply })
            .map_err(|_| "Simulation control queue is full or closed")?;
        receive
            .await
            .map_err(|_| "Simulation stopped before acknowledgment".to_string())?
    }

    /// Stop admission, finish the bounded in-flight operation and join the worker.
    /// # Errors
    /// Report a worker panic; the service owner must still close its protocol server.
    pub async fn shutdown(&self) -> Result<(), String> {
        self.cancel.cancel();
        let mut task = self.task.lock().await;
        if let Some(task) = task.take() {
            task.await.map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

impl Drop for SimulationRuntime {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn fresh_instance() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    // An ownership fence, not an authentication credential.
    format!(
        "{}-{}-{}",
        std::process::id(),
        unix_ms(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
