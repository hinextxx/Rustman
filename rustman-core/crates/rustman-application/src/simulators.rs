//! Local-service simulator use cases. Listener ownership remains behind the control port.
pub mod presets;
pub mod http_routes;
pub mod live_events;
pub mod event_presets;
pub mod event_sequence;
pub mod grpc_authoring;
pub mod profiles;
pub mod coverage;

use std::sync::Arc;

use rustman_simulator_api::{
    SimulatorCommand, SimulatorControlPort, SimulatorError, SimulatorEvent, SimulatorEventSource,
    SimulatorId, SimulatorInstance, SimulatorProfile, SimulatorResult,
};

#[derive(Clone)]
pub struct LocalSimulators(Arc<dyn SimulatorControlPort>);

pub struct LocalSimulatorEvents(Box<dyn SimulatorEventSource>);

pub fn local_simulators(
    port: impl SimulatorControlPort + 'static,
) -> (LocalSimulators, LocalSimulatorEvents) {
    let events = port.subscribe();
    (
        LocalSimulators(Arc::new(port)),
        LocalSimulatorEvents(events),
    )
}

impl LocalSimulators {
    pub async fn clear_observations(&self, simulator_id: SimulatorId) -> Result<(), SimulatorError> {
        match self.0.execute(SimulatorCommand::ClearObservations { simulator_id }).await? {
            SimulatorResult::ObservationsCleared => Ok(()),
            _ => Err(SimulatorError::Runtime("Invalid observation reset result".into())),
        }
    }
    pub async fn live_peers(&self, simulator_id: SimulatorId) -> Result<rustman_simulator_api::LivePeerSnapshot, SimulatorError> {
        match self.0.execute(SimulatorCommand::ListLivePeers { simulator_id }).await? {
            SimulatorResult::LivePeers(snapshot) => Ok(snapshot),
            _ => Err(SimulatorError::Runtime("Invalid manual peer inventory result".into())),
        }
    }
    pub async fn send_live_event_to(&self, simulator_id: SimulatorId, event: rustman_simulator_api::LiveServiceEvent, target: rustman_simulator_api::LiveEventTarget) -> Result<usize, SimulatorError> {
        target.validate()?;
        match self.0.execute(SimulatorCommand::SendLiveEventTo { simulator_id, event, target }).await? {
            SimulatorResult::LiveEventQueued { receivers } => Ok(receivers),
            _ => Err(SimulatorError::Runtime("Invalid scoped manual event result".into())),
        }
    }

    pub async fn runtime_snapshot(&self, simulator_id: SimulatorId) -> Result<rustman_simulator_api::ServiceRuntimeSnapshot, SimulatorError> {
        match self.0.execute(SimulatorCommand::RuntimeSnapshot { simulator_id }).await? {
            SimulatorResult::RuntimeSnapshot(snapshot) => Ok(snapshot),
            _ => Err(SimulatorError::Runtime("Invalid service runtime result".into())),
        }
    }
    pub async fn validate_grpc_custom(&self, config: rustman_simulator_api::GrpcCustomConfig) -> Result<(), SimulatorError> {
        config.validate()?;
        match self.0.execute(SimulatorCommand::ValidateGrpcCustom { config: Box::new(config) }).await? {
            SimulatorResult::GrpcCustomValidated => Ok(()),
            _ => Err(SimulatorError::Runtime("Invalid custom validation result".into())),
        }
    }
    pub async fn send_live_event(&self, simulator_id: SimulatorId, event: rustman_simulator_api::LiveServiceEvent) -> Result<usize, SimulatorError> {
        match self.0.execute(SimulatorCommand::SendLiveEvent { simulator_id, event }).await? {
            SimulatorResult::LiveEventQueued { receivers } => Ok(receivers),
            _ => Err(SimulatorError::Runtime("Invalid manual event result".into())),
        }
    }
    pub async fn inspect_http(&self, simulator_id: SimulatorId, action: rustman_simulator_api::HttpInspectionAction) -> Result<rustman_simulator_api::HttpInspectionSnapshot, SimulatorError> {
        match self.0.execute(SimulatorCommand::InspectHttp { simulator_id, action }).await? {
            SimulatorResult::HttpInspection(snapshot) => Ok(snapshot),
            _ => Err(SimulatorError::Runtime("Invalid HTTP inspector result".into())),
        }
    }
    pub async fn start(
        &self,
        profile: SimulatorProfile,
    ) -> Result<SimulatorInstance, SimulatorError> {
        profile.validate()?;
        match self.0.execute(SimulatorCommand::Start { profile }).await? {
            SimulatorResult::Started(instance) => Ok(instance),
            _ => Err(SimulatorError::Runtime(
                "Simulator backend returned an invalid start result".into(),
            )),
        }
    }

    pub async fn stop(&self, simulator_id: SimulatorId) -> Result<(), SimulatorError> {
        match self
            .0
            .execute(SimulatorCommand::Stop { simulator_id })
            .await?
        {
            SimulatorResult::Stopped => Ok(()),
            _ => Err(SimulatorError::Runtime(
                "Simulator backend returned an invalid stop result".into(),
            )),
        }
    }

    pub async fn reset(
        &self,
        simulator_id: SimulatorId,
    ) -> Result<SimulatorInstance, SimulatorError> {
        match self
            .0
            .execute(SimulatorCommand::Reset { simulator_id })
            .await?
        {
            SimulatorResult::Reset(instance) => Ok(instance),
            _ => Err(SimulatorError::Runtime(
                "Simulator backend returned an invalid reset result".into(),
            )),
        }
    }

    pub async fn list(&self) -> Result<Vec<SimulatorInstance>, SimulatorError> {
        match self.0.execute(SimulatorCommand::List).await? {
            SimulatorResult::Instances(instances) => Ok(instances),
            _ => Err(SimulatorError::Runtime(
                "Simulator backend returned an invalid list result".into(),
            )),
        }
    }

    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        match self.0.execute(SimulatorCommand::Shutdown).await? {
            SimulatorResult::Shutdown => Ok(()),
            _ => Err(SimulatorError::Runtime(
                "Simulator backend returned an invalid shutdown result".into(),
            )),
        }
    }
}

impl LocalSimulatorEvents {
    pub async fn recv(&mut self) -> Option<SimulatorEvent> {
        self.0.recv().await
    }
}

pub fn runtime_reset_scope(kind: rustman_simulator_api::SimulatorKind) -> Option<&'static str> {
    use rustman_simulator_api::SimulatorKind;
    match kind {
        SimulatorKind::Http => Some("Reset HTTP route sequence positions; saved routes and observation totals stay unchanged"),
        SimulatorKind::Graphql => Some("Restore the configured GraphQL counter; saved configuration and observations stay unchanged"),
        SimulatorKind::OAuth => Some("Clear issued test credentials and pending consent grants; saved configuration and observations stay unchanged"),
        SimulatorKind::Coap => Some("Request restoration of configured CoAP resource values; saved configuration and observations stay unchanged"),
        _ => None,
    }
}
