use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use rustman_simulator_api::{
    HttpServerConfig, SimulatorCommand, SimulatorConfig, SimulatorControlPort, SimulatorError,
    SimulatorEvent, SimulatorEventSource, SimulatorId, SimulatorInstance, SimulatorKind,
    SimulatorProfile, SimulatorResult, SimulatorState,
};
use tokio::sync::{broadcast, Mutex};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::process::ServerProcess;
use crate::telemetry::Telemetry;

const EVENT_CAPACITY: usize = 256;

struct RunningSimulator {
    started: std::time::Instant,
    instance: SimulatorInstance,
    telemetry: Telemetry,
    process: ServerProcess,
}

struct Shared {
    operations: tokio::sync::RwLock<()>,
    capacity: NonZeroUsize,
    instances: Mutex<HashMap<SimulatorId, RunningSimulator>>,
    events: broadcast::Sender<SimulatorEvent>,
    cancellation: CancellationToken,
    worker_executable: Option<PathBuf>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

#[derive(Clone)]
pub struct SimulatorManager(Arc<Shared>);

impl Default for SimulatorManager {
    fn default() -> Self {
        Self::new(NonZeroUsize::new(16).unwrap())
    }
}

impl SimulatorManager {
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self::build(capacity, discover_worker_executable())
    }

    pub fn with_worker_executable(
        capacity: NonZeroUsize,
        worker_executable: impl Into<PathBuf>,
    ) -> Self {
        Self::build(capacity, Some(worker_executable.into()))
    }

    fn build(capacity: NonZeroUsize, worker_executable: Option<PathBuf>) -> Self {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        Self(Arc::new(Shared {
            operations: tokio::sync::RwLock::new(()),
            capacity,
            instances: Mutex::new(HashMap::new()),
            events,
            cancellation: CancellationToken::new(),
            worker_executable,
        }))
    }

    async fn start(&self, profile: SimulatorProfile) -> Result<SimulatorInstance, SimulatorError> {
        profile.validate()?;
        if profile.scenario != "basic" {
            return Err(SimulatorError::InvalidConfiguration(format!(
                "{} does not provide the '{}' scenario",
                profile.kind.label(),
                profile.scenario
            )));
        }
        let mut instances = self.0.instances.lock().await;
        if instances.len() >= self.0.capacity.get() {
            return Err(SimulatorError::CapacityReached);
        }
        let id = SimulatorId::new(Uuid::new_v4().to_string())?;
        let telemetry = Telemetry::new(id.clone(), self.0.events.clone());
        let starting = SimulatorInstance {
            id: id.clone(),
            profile: profile.clone(),
            state: SimulatorState::Starting,
            bound_address: profile.bind,
            endpoints: Vec::new(),
            scenario_version: 1,
        };
        let _ = self
            .0
            .events
            .send(SimulatorEvent::StateChanged { instance: Box::new(starting.clone()) });
        let cancellation = self.0.cancellation.child_token();
        let process = match profile.kind {
            SimulatorKind::Coap => {
                let config = match &profile.config { SimulatorConfig::Coap(config) => config.clone(), _ => Default::default() };
                crate::coap::spawn(profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::Grpc => {
                let config = match &profile.config { SimulatorConfig::Grpc(config) => *config.clone(), _ => Default::default() };
                crate::grpc::spawn(profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::OAuth => {
                let config = match &profile.config {
                    SimulatorConfig::OAuth(config) => *config.clone(),
                    _ => Default::default(),
                };
                crate::oauth_fixture::spawn(profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::Tcp | SimulatorKind::Udp => {
                let config = match &profile.config {
                    SimulatorConfig::Tcp(config) | SimulatorConfig::Udp(config) => config.clone(),
                    _ => Default::default(),
                };
                crate::sockets::spawn(profile.kind, profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::Http => {
                let config = match &profile.config {
                    SimulatorConfig::Http(config) => config.clone(),
                    _ => HttpServerConfig::default(),
                };
                crate::http::spawn(profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::WebSocket => {
                let config = match &profile.config {
                    SimulatorConfig::WebSocket(config) => config.clone(),
                    _ => Default::default(),
                };
                crate::websocket::spawn(profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::Graphql => {
                let config = match &profile.config {
                    SimulatorConfig::Graphql(config) => config.clone(),
                    _ => Default::default(),
                };
                crate::graphql::spawn(profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::Sse => {
                let config = match &profile.config {
                    SimulatorConfig::Sse(config) => config.clone(),
                    _ => Default::default(),
                };
                crate::sse::spawn(profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::SocketIo => {
                let config = match &profile.config {
                    SimulatorConfig::SocketIo(config) => config.clone(),
                    _ => Default::default(),
                };
                crate::socketio::spawn(profile.bind, config, cancellation, telemetry.clone()).await
            }
            SimulatorKind::Mqtt => match &self.0.worker_executable {
                Some(executable) => {
                    let config = match &profile.config {
                        SimulatorConfig::Mqtt(config) => config.clone(),
                        _ => Default::default(),
                    };
                    crate::mqtt::spawn(profile.bind, config, executable, telemetry.clone()).await
                }
                None => Err(SimulatorError::WorkerUnavailable("MQTT")),
            },
        };
        let process = match process {
            Ok(process) => process,
            Err(error) => {
                // End the lifecycle on the event stream too; command completion and
                // queued Starting events may reach GUI consumers in either order.
                let mut failed = starting;
                failed.state = SimulatorState::Failed;
                let _ = self.0.events.send(SimulatorEvent::StateChanged {
                    instance: Box::new(failed),
                });
                let _ = self.0.events.send(SimulatorEvent::Failed {
                    simulator_id: Some(id),
                    message: error.to_string(),
                });
                return Err(error);
            }
        };
        let instance = SimulatorInstance {
            id: id.clone(),
            profile,
            state: SimulatorState::Ready,
            bound_address: process.bound_address,
            endpoints: process.endpoints.clone(),
            scenario_version: 1,
        };
        instances.insert(
            id,
            RunningSimulator {
                started: std::time::Instant::now(),
                instance: instance.clone(),
                telemetry,
                process,
            },
        );
        let _ = self.0.events.send(SimulatorEvent::StateChanged {
            instance: Box::new(instance.clone()),
        });
        Ok(instance)
    }

    async fn stop(&self, id: &SimulatorId) -> Result<(), SimulatorError> {
        let running = self
            .0
            .instances
            .lock()
            .await
            .remove(id)
            .ok_or_else(|| SimulatorError::NotFound(id.to_string()))?;
        let mut stopping = running.instance.clone();
        stopping.state = SimulatorState::Stopping;
        let _ = self
            .0
            .events
            .send(SimulatorEvent::StateChanged { instance: Box::new(stopping) });
        let mut stopped = running.instance.clone();
        let result = running.process.shutdown().await;
        stopped.state = if result.is_ok() {
            SimulatorState::Stopped
        } else {
            SimulatorState::Failed
        };
        let _ = self
            .0
            .events
            .send(SimulatorEvent::StateChanged { instance: Box::new(stopped) });
        result
    }

    async fn reset(&self, id: &SimulatorId) -> Result<SimulatorInstance, SimulatorError> {
        let instances = self.0.instances.lock().await;
        let running = instances
            .get(id)
            .ok_or_else(|| SimulatorError::NotFound(id.to_string()))?;
        running.process.reset()?;
        running.telemetry.reset();
        Ok(running.instance.clone())
    }

    async fn list(&self) -> Vec<SimulatorInstance> {
        let mut instances: Vec<_> = self
            .0
            .instances
            .lock()
            .await
            .values()
            .map(|running| running.instance.clone())
            .collect();
        instances.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        instances
    }

    async fn shutdown(&self) -> Result<(), SimulatorError> {
        let running: Vec<_> = self
            .0
            .instances
            .lock()
            .await
            .drain()
            .map(|(_, running)| running)
            .collect();
        let mut first_error = None;
        for running in running {
            let mut stopped = running.instance.clone();
            if let Err(error) = running.process.shutdown().await {
                stopped.state = SimulatorState::Failed;
                first_error.get_or_insert(error);
            } else {
                stopped.state = SimulatorState::Stopped;
            }
            let _ = self
                .0
                .events
                .send(SimulatorEvent::StateChanged { instance: Box::new(stopped) });
        }
        first_error.map_or(Ok(()), Err)
    }
}

fn discover_worker_executable() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RUSTMAN_SIM_WORKER") {
        return Some(path.into());
    }
    let current_executable = std::env::current_exe().ok()?;
    worker_candidates(&current_executable)
        .into_iter()
        .find(|path| path.is_file())
}

fn worker_candidates(current_executable: &Path) -> Vec<PathBuf> {
    let worker_name = if cfg!(windows) {
        "rustman-sim.exe"
    } else {
        "rustman-sim"
    };
    let mut candidates = Vec::with_capacity(3);
    if current_executable
        .file_name()
        .is_some_and(|name| name == worker_name)
    {
        candidates.push(current_executable.to_path_buf());
    }
    if let Some(directory) = current_executable.parent() {
        candidates.push(directory.join(worker_name));
        if let Some(contents) = directory.parent() {
            candidates.push(contents.join("Resources").join(worker_name));
        }
    }
    candidates
}

#[async_trait]
impl SimulatorControlPort for SimulatorManager {
    async fn execute(&self, command: SimulatorCommand) -> Result<SimulatorResult, SimulatorError> {
        if matches!(command, SimulatorCommand::Shutdown) {
            self.0.cancellation.cancel();
            // Earlier Start/Stop operations retain read leases until their owners finish.
            let _exclusive = self.0.operations.write().await;
            self.shutdown().await?;
            return Ok(SimulatorResult::Shutdown);
        }
        let _operation = self.0.operations.read().await;
        if self.0.cancellation.is_cancelled() {
            return Err(SimulatorError::Runtime("Local Services admission is closed".into()));
        }
        match command {
            SimulatorCommand::ClearObservations { simulator_id } => {
                let instances = self.0.instances.lock().await;
                let running = instances.get(&simulator_id).ok_or_else(|| SimulatorError::NotFound(simulator_id.to_string()))?;
                running.telemetry.clear_observations();
                Ok(SimulatorResult::ObservationsCleared)
            }
            SimulatorCommand::RuntimeSnapshot { simulator_id } => {
                let instances = self.0.instances.lock().await;
                let running = instances.get(&simulator_id).ok_or_else(|| SimulatorError::NotFound(simulator_id.to_string()))?;
                let [inbound_observations, outbound_observations, system_observations, resets] = running.telemetry.counts();
                Ok(SimulatorResult::RuntimeSnapshot(rustman_simulator_api::ServiceRuntimeSnapshot {
                    id: simulator_id, kind: running.instance.profile.kind,
                    configured_bind: running.instance.profile.bind, listening: running.instance.bound_address,
                    endpoints: running.instance.endpoints.clone(), uptime_ms: running.started.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
                    inbound_observations, outbound_observations, system_observations, resets,
                    observation_window: running.telemetry.observation_window(),
                    runtime_reset_supported: running.process.supports_runtime_reset(),
                    manual_receivers: running.process.live_events.as_ref().map(crate::live_events::LiveEvents::receivers)
                        .or_else(|| running.process.socketio_events.as_ref().map(crate::socketio::ManualEvents::receivers)),
                    listener_task_finished: running.process.task_finished(),
                }))
            }
            SimulatorCommand::ValidateGrpcCustom { config } => {
                tokio::task::spawn_blocking(move || crate::grpc_custom::validate(&config)).await
                    .map_err(|_| SimulatorError::Runtime("Unary schema validation interrupted".into()))??;
                Ok(SimulatorResult::GrpcCustomValidated)
            }
            SimulatorCommand::ListLivePeers { simulator_id } => {
                let instances = self.0.instances.lock().await;
                let running = instances.get(&simulator_id).ok_or_else(|| SimulatorError::NotFound(simulator_id.to_string()))?;
                let (peer_ids,total) = if let Some(sender) = &running.process.live_events {
                    let ids=sender.peer_ids(); let total=ids.len(); (ids,total)
                } else if let Some(sender) = &running.process.socketio_events { sender.peer_ids() }
                else { return Err(SimulatorError::Runtime("Manual peer inventory is unavailable for this instance".into())); };
                Ok(SimulatorResult::LivePeers(rustman_simulator_api::LivePeerSnapshot { simulator_id,peer_ids,total,limit:rustman_simulator_api::MAX_LIVE_PEER_SELECTION }))
            }
            SimulatorCommand::SendLiveEventTo { simulator_id, event, target } => {
                let instances = self.0.instances.lock().await;
                let running = instances.get(&simulator_id).ok_or_else(|| SimulatorError::NotFound(simulator_id.to_string()))?;
                target.validate()?;
                event.validate(running.instance.profile.kind)?;
                let receivers = if let Some(sender) = &running.process.live_events { sender.send_to(event,&target)? }
                    else if let Some(sender) = &running.process.socketio_events { sender.send_to(event,&target)? }
                    else { return Err(SimulatorError::Runtime("Manual events are unavailable for this instance".into())); };
                running.telemetry.record(rustman_simulator_api::TrafficDirection::System, format!("Scoped manual event queued for {receivers} receivers; not a delivery acknowledgment"));
                Ok(SimulatorResult::LiveEventQueued { receivers })
            }
            SimulatorCommand::SendLiveEvent { simulator_id, event } => {
                let instances = self.0.instances.lock().await;
                let running = instances.get(&simulator_id).ok_or_else(|| SimulatorError::NotFound(simulator_id.to_string()))?;
                event.validate(running.instance.profile.kind)?;
                let receivers = if let Some(sender) = &running.process.live_events { sender.send(event)? }
                    else if let Some(sender) = &running.process.socketio_events { sender.send(event)? }
                    else { return Err(SimulatorError::Runtime("Manual events are unavailable for this instance".into())); };
                running.telemetry.record(rustman_simulator_api::TrafficDirection::System, format!("Manual event queued for {receivers} receivers; not a delivery acknowledgment"));
                Ok(SimulatorResult::LiveEventQueued { receivers })
            }
            SimulatorCommand::InspectHttp { simulator_id, action } => {
                let instances = self.0.instances.lock().await;
                let running = instances.get(&simulator_id).filter(|entry| entry.instance.profile.kind == SimulatorKind::Http)
                    .ok_or_else(|| SimulatorError::Runtime("This HTTP service instance is no longer running".into()))?;
                Ok(SimulatorResult::HttpInspection(running.telemetry.http_inspector.inspect(action)))
            }
            SimulatorCommand::Start { profile } => {
                self.start(profile).await.map(SimulatorResult::Started)
            }
            SimulatorCommand::Stop { simulator_id } => {
                self.stop(&simulator_id).await?;
                Ok(SimulatorResult::Stopped)
            }
            SimulatorCommand::Reset { simulator_id } => {
                self.reset(&simulator_id).await.map(SimulatorResult::Reset)
            }
            SimulatorCommand::List => Ok(SimulatorResult::Instances(self.list().await)),
            SimulatorCommand::Shutdown => {
                self.shutdown().await?;
                Ok(SimulatorResult::Shutdown)
            }
        }
    }

    fn subscribe(&self) -> Box<dyn SimulatorEventSource> {
        Box::new(BroadcastEventSource(self.0.events.subscribe()))
    }
}

struct BroadcastEventSource(broadcast::Receiver<SimulatorEvent>);

#[async_trait]
impl SimulatorEventSource for BroadcastEventSource {
    async fn recv(&mut self) -> Option<SimulatorEvent> {
        match self.0.recv().await {
            Ok(event) => Some(event),
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                Some(SimulatorEvent::Lagged { skipped })
            }
            Err(broadcast::error::RecvError::Closed) => None,
        }
    }
}
