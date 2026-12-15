use std::net::SocketAddr;

use rustman_simulator_api::{SimulatorEndpoint, SimulatorError};
use tokio::process::Child;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub(crate) struct ServerProcess {
    pub live_events: Option<crate::live_events::LiveEvents>,
    pub socketio_events: Option<crate::socketio::ManualEvents>,
    pub bound_address: SocketAddr,
    pub endpoints: Vec<SimulatorEndpoint>,
    owner: Option<ProcessOwner>,
    reset: Option<Box<dyn Fn() -> Result<(), SimulatorError> + Send + Sync>>,
}

enum ProcessOwner {
    Task {
        task: JoinHandle<Result<(), SimulatorError>>,
        cancellation: CancellationToken,
    },
    Child(Child),
}

impl ServerProcess {
    pub fn task_finished(&self) -> Option<bool> {
        match self.owner.as_ref() { Some(ProcessOwner::Task { task, .. }) => Some(task.is_finished()), _ => None }
    }
    pub fn task(
        bound_address: SocketAddr,
        endpoints: Vec<SimulatorEndpoint>,
        task: JoinHandle<Result<(), SimulatorError>>,
        cancellation: CancellationToken,
    ) -> Self {
        Self {
            live_events: None,
            socketio_events: None,
            bound_address,
            endpoints,
            reset: None,
            owner: Some(ProcessOwner::Task { task, cancellation }),
        }
    }

    pub fn child(
        bound_address: SocketAddr,
        endpoints: Vec<SimulatorEndpoint>,
        child: Child,
    ) -> Self {
        Self {
            live_events: None,
            socketio_events: None,
            bound_address,
            endpoints,
            reset: None,
            owner: Some(ProcessOwner::Child(child)),
        }
    }

    pub fn with_reset(mut self, reset: impl Fn() -> Result<(), SimulatorError> + Send + Sync + 'static) -> Self {
        self.reset = Some(Box::new(reset));
        self
    }

    pub fn reset(&self) -> Result<(), SimulatorError> {
        self.reset.as_ref().ok_or_else(|| SimulatorError::Runtime("This service has no resettable runtime values; clear observations separately".into()))?()
    }

    pub fn supports_runtime_reset(&self) -> bool { self.reset.is_some() }

    pub async fn shutdown(mut self) -> Result<(), SimulatorError> {
        match self
            .owner
            .take()
            .expect("server process owner is present until shutdown")
        {
            ProcessOwner::Task { task, cancellation } => {
                cancellation.cancel();
                task.await
                    .map_err(|error| SimulatorError::Runtime(error.to_string()))?
            }
            ProcessOwner::Child(mut child) => {
                if child
                    .try_wait()
                    .map_err(|error| SimulatorError::Runtime(error.to_string()))?
                    .is_none()
                {
                    child
                        .start_kill()
                        .map_err(|error| SimulatorError::Runtime(error.to_string()))?;
                }
                child
                    .wait()
                    .await
                    .map_err(|error| SimulatorError::Runtime(error.to_string()))?;
                Ok(())
            }
        }
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        match self.owner.as_mut() {
            Some(ProcessOwner::Task { cancellation, .. }) => cancellation.cancel(),
            Some(ProcessOwner::Child(child)) => {
                let _ = child.start_kill();
            }
            None => {}
        }
    }
}
