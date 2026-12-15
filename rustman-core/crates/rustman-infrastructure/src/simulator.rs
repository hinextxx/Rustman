//! Desktop composition for the application-owned local simulator use cases.

use std::num::NonZeroUsize;

use rustman_application::simulators::{local_simulators, LocalSimulatorEvents, LocalSimulators};
use rustman_simulator::SimulatorManager;

pub fn assemble_local_simulators(
    capacity: NonZeroUsize,
) -> (LocalSimulators, LocalSimulatorEvents) {
    local_simulators(SimulatorManager::new(capacity))
}
