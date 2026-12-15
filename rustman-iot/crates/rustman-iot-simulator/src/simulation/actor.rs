use super::{
    mpsc, unix_ms, watch, Arc, CancellationToken, ControlMessage, DataValue, HashSet, PointRuntime,
    SimulationAction, SimulationControl, SimulationControlResult, SimulationRule,
    SimulationSnapshot, SimulationTarget, ApplyFailure, SimulationUpdateOutcome,
};
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior};

const APPLY_TIMEOUT: Duration = Duration::from_secs(2);
const OBSERVATION_BUDGET: Duration = Duration::from_millis(50);

pub(super) struct Actor {
    points: Vec<PointRuntime>,
    target: Arc<dyn SimulationTarget>,
    state: SimulationSnapshot,
    publish: watch::Sender<SimulationSnapshot>,
    receive: mpsc::Receiver<ControlMessage>,
    cancel: CancellationToken,
    clock: Instant,
    observation_cursor: usize,
}

impl Actor {
    pub fn new(
        points: Vec<PointRuntime>,
        target: Arc<dyn SimulationTarget>,
        state: SimulationSnapshot,
        publish: watch::Sender<SimulationSnapshot>,
        receive: mpsc::Receiver<ControlMessage>,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            points,
            target,
            state,
            publish,
            receive,
            cancel,
            clock: Instant::now(),
            observation_cursor: 0,
        }
    }

    pub async fn run(mut self) {
        let mut timer = tokio::time::interval(Duration::from_millis(20));
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut last_observation = Instant::now() - Duration::from_secs(1);
        loop {
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => break,
                message = self.receive.recv() => {
                    let Some(message) = message else { break; };
                    self.respond(message).await;
                }
                _ = timer.tick() => {
                    let observe = last_observation.elapsed() >= Duration::from_millis(250);
                    for index in 0..self.points.len() {
                        if self.cancel.is_cancelled() { break; }
                        if let Ok(message) = self.receive.try_recv() { self.respond(message).await; }
                        if self.state.requires_restart { break; }
                        self.tick_point(index).await;
                        if index % 16 == 0 { tokio::task::yield_now().await; }
                    }
                    if observe {
                        // Read-only previews have a total budget, not one deadline per point.
                        // Rotate after a slow target so it cannot starve the rest of the table.
                        let deadline = Instant::now() + OBSERVATION_BUDGET;
                        for _ in 0..self.points.len() {
                            if self.cancel.is_cancelled() || self.state.requires_restart || Instant::now() >= deadline { break; }
                            if let Ok(message) = self.receive.try_recv() { self.respond(message).await; }
                            if self.cancel.is_cancelled() || self.state.requires_restart { break; }
                            let index = self.observation_cursor % self.points.len();
                            self.observation_cursor = (index + 1) % self.points.len();
                            self.observe(index, deadline).await;
                        }
                        last_observation = Instant::now();
                        self.refresh();
                    }
                }
            }
        }
        self.receive.close();
        while let Ok(message) = self.receive.try_recv() {
            let _ = message
                .reply
                .send(Err("Simulation stopped before applying this command".into()));
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn refresh(&mut self) -> SimulationSnapshot {
        self.state.points = self
            .points
            .iter()
            .map(|p| {
                let mut snapshot = p.snapshot.clone();
                snapshot.phase = p.generator.phase();
                snapshot
            })
            .collect();
        self.publish.send_replace(self.state.clone());
        self.state.clone()
    }

    async fn respond(&mut self, message: ControlMessage) {
        // Cancellation of a GUI wait does not imply an admitted command was cancelled.
        let result = self.control(message.command).await;
        let _ = message.reply.send(result);
    }

    async fn control(
        &mut self,
        command: SimulationControl,
    ) -> Result<SimulationControlResult, String> {
        if self.cancel.is_cancelled() {
            return Err("Simulation is stopping".into());
        }
        if command.instance_id != self.state.instance_id || command.revision != self.state.revision
        {
            return Err(
                "Stale simulation instance or control revision; refresh before retrying".into(),
            );
        }
        if self.state.requires_restart {
            return Err("An update outcome is unknown; stop and restart the service".into());
        }
        if command.point_ids.is_empty() || command.point_ids.len() > 1024 {
            return Err("Select 1..1024 points".into());
        }
        let mut unique = HashSet::new();
        let mut prepared = Vec::new();
        for id in command.point_ids {
            if !unique.insert(id.clone()) {
                return Err("Duplicate control target".into());
            }
            let index = self
                .points
                .iter()
                .position(|p| p.definition.id == id)
                .ok_or("Unknown control target")?;
            let point = &self.points[index];
            let mut generator = point.generator.clone();
            let value = generator.control(&command.action, self.now())?;
            if let Some(value) = &value {
                let mut candidate = point.definition.clone();
                candidate.value = value.clone();
                candidate.simulation = SimulationRule::Static;
                self.target.validate(&[candidate])?;
            }
            prepared.push((index, generator, value));
        }
        self.state.revision = self
            .state
            .revision
            .checked_add(1)
            .ok_or("Control revision exhausted")?;
        let mut failures = Vec::new();
        for (index, mut generator, value) in prepared {
            if self.cancel.is_cancelled() || self.state.requires_restart {
                failures.push((
                    self.points[index].definition.id.clone(),
                    "Service is stopping or requires restart".into(),
                ));
                continue;
            }
            if let Some(value) = value {
                if let Err(error) = self.apply(index, value).await {
                    failures.push((self.points[index].definition.id.clone(), error));
                    continue;
                }
            }
            if matches!(
                command.action,
                SimulationAction::Start | SimulationAction::Resume
            ) {
                // Exclude the acknowledged initial-write latency from the new active interval.
                generator = self.points[index].generator.clone();
                generator.control(&command.action, self.now())?;
            }
            let point = &mut self.points[index];
            point.generator = generator;
            point.snapshot.error = None;
            if matches!(
                command.action,
                SimulationAction::Reset | SimulationAction::Start
            ) {
                point.snapshot.skipped = 0;
            }
        }
        Ok(SimulationControlResult {
            snapshot: self.refresh(),
            failures,
        })
    }

    async fn tick_point(&mut self, index: usize) {
        let sample = match self.points[index].generator.due(self.now()) {
            Ok(Some(sample)) => sample,
            Ok(None) => return,
            Err(error) => {
                self.fault(index, &error);
                return;
            }
        };
        if self.apply(index, sample.value.clone()).await.is_ok() {
            let point = &mut self.points[index];
            point.generator.acknowledge(&sample);
            point.snapshot.skipped = point.snapshot.skipped.saturating_add(sample.skipped);
        }
    }

    async fn apply(&mut self, index: usize, value: DataValue) -> Result<(), String> {
        let outcome = tokio::time::timeout(
            APPLY_TIMEOUT,
            self.target.apply(&self.points[index].definition, value),
        )
        .await;
        match outcome {
            Ok(Ok(value)) => {
                let point = &mut self.points[index];
                point.snapshot.last_applied = Some(value);
                point.snapshot.applied_unix_ms = Some(unix_ms());
                point.snapshot.update_outcome = Some(SimulationUpdateOutcome::Applied);
                point.snapshot.observed = None;
                point.snapshot.observed_unix_ms = None;
                point.snapshot.observed_native = None;
                Ok(())
            }
            Ok(Err(ApplyFailure::Rejected(error))) => {
                self.points[index].snapshot.update_outcome = Some(SimulationUpdateOutcome::Rejected);
                self.fault(index, &error);
                Err(error)
            }
            Ok(Err(ApplyFailure::Unknown(error))) => {
                self.unknown(index, &error);
                Err(error)
            }
            Err(_) => {
                let error =
                    "Local update deadline exceeded; outcome unknown. Stop and restart the service"
                        .to_string();
                self.unknown(index, &error);
                Err(error)
            }
        }
    }

    fn unknown(&mut self, index: usize, error: &str) {
        self.state.requires_restart = true;
        self.points[index].snapshot.update_outcome = Some(SimulationUpdateOutcome::Unknown);
        for i in 0..self.points.len() {
            self.fault(i, error);
        }
    }

    fn fault(&mut self, index: usize, error: &str) {
        let point = &mut self.points[index];
        point.generator.fault();
        point.snapshot.error = Some(error.chars().take(512).collect());
        point.snapshot.observed = None;
        point.snapshot.observed_unix_ms = None;
        point.snapshot.observed_native = None;
    }

    async fn observe(&mut self, index: usize, deadline: Instant) {
        if !self.state.capabilities.observed_values { return; }
        let result = tokio::select! {
            biased;
            () = self.cancel.cancelled() => return,
            result = tokio::time::timeout_at(deadline, self.target.read(&self.points[index].definition)) => result,
        };
        let snapshot = &mut self.points[index].snapshot;
        if let Ok(Ok(value)) = result {
            snapshot.observed_unix_ms = value.as_ref().map(|_| unix_ms());
            snapshot.observed_native = value.as_ref().and_then(|v| v.native.clone());
            snapshot.observed = value.map(|v| v.value);
        } else {
            snapshot.observed = None;
            snapshot.observed_unix_ms = None;
            snapshot.observed_native = None;
        }
    }
}
