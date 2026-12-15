use super::{EventSender, BackendCommand, BackendResult, IndustrialEvent, RuntimeState};
use rustman_iot_api::simulation::SimulationControl;

impl RuntimeState {
    pub(super) async fn poll_simulation(&mut self, events: &EventSender) {
        if !self.simulation_visible
            || self.simulation_poll_failed
            || self.simulator_protocol.as_ref().and_then(rustman_iot_api::simulation::SimulationCapabilities::for_id).is_none()
        {
            return;
        }
        let Some(simulator_id) = self.simulator_id.clone() else {
            return;
        };
        let result = self
            .request(BackendCommand::GetSimulationSnapshot {
                simulator_id: simulator_id.clone(),
            })
            .await;
        match result {
            Ok(BackendResult::SimulationSnapshot(snapshot)) => {
                // Live previews are expendable. Control acknowledgments are not.
                let _ = events.try_send(IndustrialEvent::SimulationSnapshot { simulator_id, snapshot });
            }
            other => {
                self.simulation_poll_failed = true;
                let (message, retryable) = match other {
                    Ok(BackendResult::SimulationStaticOnly { reason }) => (reason, false),
                    Err(error) => (format!("Snapshot unavailable: {error}"), true),
                    _ => ("Invalid simulation snapshot response".into(), true),
                };
                let _ = events.send(IndustrialEvent::SimulationUnavailable { simulator_id, message, retryable }).await;
            }
        }
    }

    pub(super) async fn control_simulation(
        &mut self,
        simulator_id: String,
        control: SimulationControl,
        events: &EventSender,
    ) {
        let result = if self.simulator_id.as_ref() != Some(&simulator_id) {
            Err("The local service has changed".into())
        } else {
            match self
                .request(BackendCommand::ControlSimulation {
                    simulator_id: simulator_id.clone(),
                    control,
                })
                .await
            {
                Ok(BackendResult::SimulationControlled(result)) => Ok(result),
                Ok(_) => Err("Invalid simulation control response".into()),
                Err(error) => Err(error),
            }
        };
        let _ = events
            .send(IndustrialEvent::SimulationControlled {
                simulator_id,
                result,
            })
            .await;
    }
}
