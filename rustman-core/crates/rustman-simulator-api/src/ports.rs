use async_trait::async_trait;

use crate::{SimulatorCommand, SimulatorError, SimulatorEvent, SimulatorResult};

#[async_trait]
pub trait SimulatorControlPort: Send + Sync {
    async fn execute(&self, command: SimulatorCommand) -> Result<SimulatorResult, SimulatorError>;
    fn subscribe(&self) -> Box<dyn SimulatorEventSource>;
}

#[async_trait]
pub trait SimulatorEventSource: Send {
    async fn recv(&mut self) -> Option<SimulatorEvent>;
}
