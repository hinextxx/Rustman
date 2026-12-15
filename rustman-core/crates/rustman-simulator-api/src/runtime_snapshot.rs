use crate::{SimulatorEndpoint, SimulatorId, SimulatorKind};
use serde::{Deserialize, Serialize};

/// Explicit current-instance observations; counts are events, not requests/bytes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ServiceRuntimeSnapshot {
    pub id: SimulatorId,
    pub kind: SimulatorKind,
    pub configured_bind: std::net::SocketAddr,
    pub listening: std::net::SocketAddr,
    pub endpoints: Vec<SimulatorEndpoint>,
    pub uptime_ms: u64,
    pub inbound_observations: u64,
    pub outbound_observations: u64,
    pub system_observations: u64,
    pub resets: u64,
    pub observation_window: u64,
    pub runtime_reset_supported: bool,
    pub manual_receivers: Option<usize>,
    pub listener_task_finished: Option<bool>,
}
