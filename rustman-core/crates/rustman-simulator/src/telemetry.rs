use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rustman_simulator_api::{SimulatorEvent, SimulatorId, TrafficDirection};
use tokio::sync::broadcast;

#[derive(Clone)]
pub(crate) struct Telemetry {
    pub http_inspector: crate::http_inspection::Inspector,
    simulator_id: SimulatorId,
    sequence: Arc<AtomicU64>,
    counts: Arc<[AtomicU64; 4]>,
    observation_window: Arc<AtomicU64>,
    events: broadcast::Sender<SimulatorEvent>,
}

impl Telemetry {
    pub fn new(simulator_id: SimulatorId, events: broadcast::Sender<SimulatorEvent>) -> Self {
        Self {
            http_inspector: Default::default(),
            simulator_id,
            sequence: Arc::new(AtomicU64::new(0)),
            counts: Arc::new(std::array::from_fn(|_| AtomicU64::new(0))),
            observation_window: Arc::new(AtomicU64::new(0)),
            events,
        }
    }

    pub fn record(&self, direction: TrafficDirection, summary: impl Into<String>) {
        let index = match direction { TrafficDirection::ClientToServer => 0, TrafficDirection::ServerToClient => 1, TrafficDirection::System => 2 };
        self.counts[index].fetch_add(1, Ordering::Relaxed);
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.events.send(SimulatorEvent::Traffic {
            simulator_id: self.simulator_id.clone(),
            sequence,
            direction,
            summary: summary.into(),
        });
    }

    pub fn peers(&self, peers: Vec<std::net::SocketAddr>) {
        let _ = self.events.send(SimulatorEvent::PeersChanged { simulator_id: self.simulator_id.clone(), peers });
    }

    pub fn reset(&self) {
        self.counts[3].fetch_add(1, Ordering::Relaxed);
        self.sequence.store(0, Ordering::Relaxed);
        let _ = self.events.send(SimulatorEvent::Reset {
            simulator_id: self.simulator_id.clone(),
        });
    }

    pub fn counts(&self) -> [u64; 4] { std::array::from_fn(|i| self.counts[i].load(Ordering::Relaxed)) }
    pub fn observation_window(&self) -> u64 { self.observation_window.load(Ordering::Relaxed) }
    pub fn clear_observations(&self) {
        for counter in &self.counts[..3] { counter.store(0, Ordering::Relaxed); }
        self.observation_window.fetch_add(1, Ordering::Relaxed);
        self.record(TrafficDirection::System, "Observation counters cleared; runtime values and saved configuration unchanged");
    }
}
