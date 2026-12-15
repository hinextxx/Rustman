//! Local generation is separate from remote command permission and completion.
use super::{model::StationModel, UpdateRequest};
use iec104::rtu_server::{RtuHandleError, SetPointError};
use rustman_iot_api::{
    iec104::Iec104StationUpdate,
    simulation::{
        SimulationCapabilities, SimulationObservation,
    },
    DataValue, SimulatorDataPoint,
};
use rustman_iot_simulator::simulation::{ApplyFailure, SimulationTarget, TargetFuture};
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

pub(super) struct Target {
    pub updates: mpsc::Sender<UpdateRequest>,
    pub model: Arc<StationModel>,
}

pub(super) fn classify_update_error(error: &RtuHandleError) -> ApplyFailure {
    // Broadcast failure occurs after upstream mutates its model. Never retry it.
    match error {
        RtuHandleError::ActorStopped
        | RtuHandleError::SetPoint {
            source: SetPointError::BroadcastFailed { .. },
        } => ApplyFailure::Unknown(error.to_string()),
        _ => ApplyFailure::Rejected(error.to_string()),
    }
}

pub(super) async fn send_update(
    updates: &mpsc::Sender<UpdateRequest>,
    update: Iec104StationUpdate,
) -> Result<(), ApplyFailure> {
    let (tx, rx) = oneshot::channel();
    updates
        .try_send((update, tx))
        .map_err(|_| ApplyFailure::Rejected("Station update queue unavailable".into()))?;
    tokio::time::timeout(Duration::from_millis(1500), rx)
        .await
        .map_err(|_| {
            ApplyFailure::Unknown(
                "Admitted station update timed out; stop and restart before further updates".into(),
            )
        })?
        .map_err(|_| ApplyFailure::Unknown("Station worker stopped before acknowledgment".into()))?
}

impl SimulationTarget for Target {
    fn capabilities(&self) -> SimulationCapabilities {
        SimulationCapabilities::for_protocol("iec104").expect("qualified built-in simulator")
    }

    fn validate(&self, points: &[SimulatorDataPoint]) -> Result<(), String> {
        for p in points {
            self.model.update(&Iec104StationUpdate {
                target: p.target.clone(),
                value: p.value.clone(),
                quality: self.model.quality,
            })?;
        }
        Ok(())
    }

    fn apply<'a>(
        &'a self,
        point: &'a SimulatorDataPoint,
        value: DataValue,
    ) -> TargetFuture<'a, DataValue, ApplyFailure> {
        Box::pin(async move {
            send_update(
                &self.updates,
                Iec104StationUpdate {
                    target: point.target.clone(),
                    value: value.clone(),
                    quality: self.model.quality,
                },
            )
            .await?;
            Ok(value)
        })
    }

    fn read<'a>(
        &'a self,
        _: &'a SimulatorDataPoint,
    ) -> TargetFuture<'a, Option<SimulationObservation>> {
        // Upstream exposes no local model readback. A cached acknowledgment is not observation.
        Box::pin(async { Ok(None) })
    }
}
