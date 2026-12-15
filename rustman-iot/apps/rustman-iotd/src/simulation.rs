use super::{
    Arc, Backend, BackendFailure, BackendFailureKind, BackendResult, RunningSimulator,
    SimulatorProfile,
};
use rustman_iot_api::simulation::{SimulationCapabilities, SimulationControl, SimulationRule};
use rustman_iot_simulator::simulation::SimulationRuntime;

fn invalid(message: impl Into<String>) -> BackendFailure {
    BackendFailure::new(BackendFailureKind::InvalidRequest, message)
}

impl Backend {
    pub(super) async fn start_configured_simulator(
        &self,
        mut profile: SimulatorProfile,
    ) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        profile.validate().map_err(invalid)?;
        for point in &mut profile.points {
            point.enabled &= point.device_id.is_empty()
                || profile.devices.iter().any(|device| device.id == point.device_id && device.enabled);
        }
        let capability = SimulationCapabilities::for_id(&profile.protocol);
        let qualified = capability.is_some();
        if !qualified
            && profile
                .points
                .iter()
                .any(|p| p.enabled && p.simulation != SimulationRule::Static)
        {
            return Err(invalid("Per-point simulation is not yet qualified for this protocol; static service behavior remains available"));
        }
        let points = profile.points.clone();
        let devices = profile.devices.clone();
        let result = self.start_configured_simulator_inner(profile).await?;
        let BackendResult::SimulatorStarted(info) = &result else {
            return Ok(result);
        };
        // Generation qualification must not remove an existing static wire workflow.
        // Mixed dynamic/unsupported profiles still fail explicit runtime admission.
        let static_only = points.iter().all(|p| !p.enabled || p.simulation == SimulationRule::Static);
        let unsupported_static = static_only && capability.as_ref().is_some_and(|caps| points.iter()
            .filter(|p| p.enabled).any(|p| !caps.supports(&p.data_type, &p.simulation)
                || matches!(p.value, rustman_iot_api::DataValue::List(_))));
        if !qualified || unsupported_static {
            return Ok(result);
        }
        let (target, runtime_points) = match self.simulators.read().await.get(&info.id) {
            Some(RunningSimulator::Modbus(s)) => (s.simulation_target(&devices), points.clone()),
            Some(RunningSimulator::ModbusRtu(s)) => (s.simulation_target(&devices), points.clone()),
            Some(RunningSimulator::MitsubishiMc(s)) => (Ok(s.simulation_target()), points.clone()),
            Some(RunningSimulator::Iec104(s)) => (Ok(s.simulation_target()), points.clone()),
            Some(RunningSimulator::Dlt645(s)) => (Ok(s.simulation_target()), points.clone()),
            Some(RunningSimulator::BacnetIp { simulator, .. }) => (Ok(simulator.simulation_target()),
                if points.is_empty() { simulator.points().to_vec() } else { points.clone() }),
            Some(RunningSimulator::OmronFins { simulator, .. }) => (Ok(simulator.simulation_target()), points.clone()),
            Some(RunningSimulator::OpcUa(s)) => (
                Ok(s.simulation_target()),
                if points.is_empty() { s.points().to_vec() } else { points.clone() },
            ),
            _ => (Err("Local simulator was removed before initialization".into()), points.clone()),
        };
        let runtime = target.and_then(|target| {
            if Some(target.capabilities()) != capability {
                return Err("Installed simulator does not match its declared capabilities".into());
            }
            SimulationRuntime::spawn(runtime_points, target)
        });
        match runtime {
            Ok(runtime) => {
                self.simulations
                    .write()
                    .await
                    .insert(info.id.clone(), Arc::new(runtime));
            }
            Err(error) => {
                self.stop_simulator_inner(&info.id).await?;
                return Err(invalid(error));
            }
        }
        Ok(result)
    }

    async fn simulation(&self, id: &str) -> Result<Arc<SimulationRuntime>, BackendFailure> {
        self.simulations
            .read()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| {
                BackendFailure::new(
                    BackendFailureKind::SimulatorUnavailable,
                    "No qualified scalar simulation runtime for this profile; basic service remains available",
                )
            })
    }

    pub(super) async fn simulation_snapshot(
        &self,
        id: &str,
    ) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        if let Some(runtime) = self.simulations.read().await.get(id) {
            return Ok(BackendResult::SimulationSnapshot(runtime.snapshot()));
        }
        if self.simulators.read().await.contains_key(id) {
            return Ok(BackendResult::SimulationStaticOnly {
                reason: "Static-only profile: the basic service is available; scalar generation is not qualified for these definitions".into(),
            });
        }
        Err(BackendFailure::new(BackendFailureKind::SimulatorUnavailable, "The local service no longer exists"))
    }

    pub(super) async fn control_simulation(
        &self,
        id: &str,
        command: SimulationControl,
    ) -> Result<BackendResult, BackendFailure> {
        let runtime = self.simulation(id).await?;
        runtime
            .control(command)
            .await
            .map(BackendResult::SimulationControlled)
            .map_err(invalid)
    }
}
