//! Bounded live simulation around the unchanged upstream RTU handle.
mod model;
mod policy;
mod simulation;
use crate::{protocol_config, worker::Worker};
use iec104::{
    config::ServerConfig,
    rtu_server::{start_rtu_server_ephemeral, RtuInitialPoint, RtuServer},
};
use model::StationModel;
use rustman_iot_api::{
    iec104::Iec104StationUpdate, ProtocolId, SimulatorEvent, SimulatorEventKind, SimulatorProfile,
};
use rustman_iot_simulator::SimulatorEventLog;
use std::{net::SocketAddr, time::Duration};
use tokio::sync::{mpsc, oneshot};

use rustman_iot_simulator::simulation::ApplyFailure;
use std::sync::Arc;

type UpdateRequest = (Iec104StationUpdate, oneshot::Sender<Result<(), ApplyFailure>>);

pub struct Iec104Simulator {
    address: SocketAddr,
    worker: Worker,
    events: SimulatorEventLog,
    updates: mpsc::Sender<UpdateRequest>,
    model: Arc<StationModel>,
}

impl Iec104Simulator {
    /// Starts a loopback station on an owned runtime.
    /// # Errors
    /// Rejects invalid profiles, unavailable binds and startup failures.
    pub async fn start(profile: SimulatorProfile) -> Result<Self, String> {
        let model = Arc::new(StationModel::validate(&profile)?);
        let retained_model = model.clone();
        let (ready, wait) = oneshot::channel();
        let (updates, mut receive) = mpsc::channel::<UpdateRequest>(8);
        let events = SimulatorEventLog::new(128);
        let log = events.clone();
        let worker = Worker::spawn(async move {
            let config = ServerConfig {
                address: model.bind.ip().to_string(),
                port: model.bind.port(),
                protocol: protocol_config(Duration::from_secs(5)),
                tls: None,
            };
            let points: Vec<_> = model
                .points
                .iter()
                .map(|p| RtuInitialPoint::new(p.address, p.initial.clone()))
                .collect();
            let started = if model.bind.port() == 0 {
                start_rtu_server_ephemeral(
                    config,
                    points,
                    policy::commands(&model, log.clone()),
                    policy::system_handlers(),
                )
                .await
            } else {
                RtuServer::start_with_system_handlers(
                    config,
                    points,
                    policy::commands(&model, log.clone()),
                    policy::system_handlers(),
                )
                .await
                .map(|handle| (handle, model.bind))
            };
            let (handle, address) = match started {
                Ok(started) => started,
                Err(error) => {
                    let _ = ready.send(Err(error.to_string()));
                    return;
                }
            };
            let _ = ready.send(Ok(address));
            loop {
                tokio::select! {
                    Some((update, reply)) = receive.recv() => {
                        let result = match model.update(&update) {
                            Ok((address, value)) => tokio::time::timeout(Duration::from_secs(2), handle.set_point(address, value)).await
                                .map_err(|_| ApplyFailure::Unknown("Live update timed out; outcome unknown".into())).and_then(|r| r.map_err(|error| simulation::classify_update_error(&error))),
                            Err(error) => Err(ApplyFailure::Rejected(error)),
                        };
                        log.record(SimulatorEvent::new(ProtocolId::Iec104, SimulatorEventKind::Response,
                            result.as_ref().map_or_else(|error| format!("Live update failed: {error:?}"), |()| format!("Live point {} updated (quality 0x{:02X}); saved initial value unchanged", update.target, update.quality))));
                        let _ = reply.send(result);
                    },

                }
            }
        })?;
        let address = tokio::time::timeout(Duration::from_secs(5), wait)
            .await
            .map_err(|_| "Station startup timed out")?
            .map_err(|_| "Station worker stopped")??;
        events.record(SimulatorEvent::new(
            ProtocolId::Iec104,
            SimulatorEventKind::Response,
            "Station ready; clock sync, reset and counter system commands are explicitly rejected",
        ));
        Ok(Self {
            address,
            worker,
            events,
            updates,
            model: retained_model,
        })
    }

    /// Applies a live value without changing the saved initial profile.
    /// # Errors
    /// Rejects invalid points, full queues and stopped workers.
    pub async fn update(&self, update: Iec104StationUpdate) -> Result<(), String> {
        simulation::send_update(&self.updates, update).await.map_err(|error| format!("{error:?}"))
    }
    pub fn simulation_target(&self) -> Arc<dyn rustman_iot_simulator::simulation::SimulationTarget> {
        Arc::new(simulation::Target { updates: self.updates.clone(), model: self.model.clone() })
    }
    pub fn address(&self) -> SocketAddr {
        self.address
    }
    pub fn events_after(&self, after: u64, limit: usize) -> Vec<SimulatorEvent> {
        self.events.events_after(after, limit)
    }
    /// Stops the runtime and waits for sockets and periodic work to be released.
    /// # Errors
    /// Reserved for shutdown failures; current teardown is infallible.
    pub async fn shutdown(&self) -> Result<(), String> {
        self.worker.shutdown().await;
        Ok(())
    }
}
