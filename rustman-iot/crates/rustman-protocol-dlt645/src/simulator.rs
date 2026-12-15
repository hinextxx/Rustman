//! Rustman owns meter data and service lifetime; upstream owns every wire frame.
mod model;
mod simulation;
use crate::transport::{self, Stream};
use dlt645_2007::{ApplicationBody, ControlCode, Direction, Frame, FunctionCode};
use model::Model;
use rustman_iot_api::{
    dlt645::{Dlt645Connection, Dlt645Transport},
    Endpoint, ProtocolId, SimulatorEvent, SimulatorEventKind, SimulatorProfile,
};
use rustman_iot_simulator::SimulatorEventLog;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    net::TcpListener,
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

pub struct Dlt645Simulator {
    endpoint: Endpoint,
    stop: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
    events: SimulatorEventLog,
    target: Arc<simulation::Target>,
}
impl Dlt645Simulator {
    /// # Errors
    /// Rejects invalid profiles, non-loopback TCP binds and unavailable transports.
    pub async fn start(profile: SimulatorProfile) -> Result<Self, String> {
        let model = Arc::new(Model::new(&profile)?);
        let target = Arc::new(simulation::Target { model: model.clone(), points: profile.points.clone() });
        let stop = CancellationToken::new();
        let stopped = stop.clone();
        let events = SimulatorEventLog::new(128);
        let log = events.clone();
        let (config, task) = if let Some(settings) = model.serial.clone() {
            let config = Dlt645Connection {
                transport: Dlt645Transport::Serial {
                    settings,
                },
                timeout_ms: 2000,
            };
            let stream = transport::open(&config).await?;
            let task = tokio::spawn(async move {
                tokio::select! { () = stopped.cancelled() => {}, () = serve(stream,model,log,false) => {} }
            });
            (config, task)
        } else {
            let address = profile
                .bind
                .parse::<std::net::SocketAddr>()
                .map_err(|e| e.to_string())?;
            if !address.ip().is_loopback() {
                return Err("DL/T 645 local TCP service must bind loopback".into());
            }
            let listener = TcpListener::bind(address)
                .await
                .map_err(|e| e.to_string())?;
            let address = listener.local_addr().map_err(|e| e.to_string())?;
            let config = Dlt645Connection {
                transport: Dlt645Transport::Tcp {
                    host: address.ip().to_string(),
                    port: address.port(),
                },
                timeout_ms: 2000,
            };
            let task = tokio::spawn(async move {
                let mut clients = JoinSet::new();
                loop {
                    tokio::select! {
                        () = stopped.cancelled() => break,
                        _ = clients.join_next(), if !clients.is_empty() => {},
                        accepted = listener.accept() => {
                            let Ok((stream,_)) = accepted else { break; };
                            if clients.len() < 8 { clients.spawn(serve(Box::new(stream), model.clone(), log.clone(),true)); }
                        }
                    }
                }
                clients.abort_all();
                while clients.join_next().await.is_some() {}
            });
            (config, task)
        };
        let mut endpoint = match &config.transport {
            Dlt645Transport::Tcp { host, port } => Endpoint::new(host, *port),
            Dlt645Transport::Serial { settings } => Endpoint::new(&settings.device, 0),
        };
        endpoint.options = config.options()?.endpoint.options;
        Ok(Self {
            endpoint,
            stop,
            task: Mutex::new(Some(task)),
            events,
            target,
        })
    }
    pub fn endpoint(&self) -> Endpoint {
        self.endpoint.clone()
    }
    pub fn simulation_target(&self) -> Arc<dyn rustman_iot_simulator::simulation::SimulationTarget> {
        self.target.clone()
    }
    pub fn events_after(&self, after: u64, limit: usize) -> Vec<SimulatorEvent> {
        self.events.events_after(after, limit.min(128))
    }
    /// # Errors
    /// Reports worker failure after stopping all owned connections.
    pub async fn shutdown(&self) -> Result<(), String> {
        self.stop.cancel();
        let task = self.task.lock().map_err(|e| e.to_string())?.take();
        if let Some(task) = task {
            task.await.map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
impl Drop for Dlt645Simulator {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn serve(mut stream: Stream, model: Arc<Model>, log: SimulatorEventLog, idle_timeout: bool) {
    let mut buffered = Vec::new();
    loop {
        let received = if idle_timeout {
            tokio::time::timeout(
                Duration::from_secs(30),
                transport::receive(&mut stream, &mut buffered),
            )
            .await
            .unwrap_or_else(|_| Err("Idle connection expired".into()))
        } else {
            transport::receive(&mut stream, &mut buffered).await
        };
        let request = match received {
            Ok(request) => request,
            Err(error) => {
                log.record(SimulatorEvent::new(
                    ProtocolId::Dlt645,
                    SimulatorEventKind::Error,
                    error,
                ));
                break;
            }
        };
        let meter = request.address.to_decimal_string();
        if request.address.has_wildcard()
            || request.address.is_broadcast()
            || request.control.direction != Direction::MasterToSlave
        {
            continue;
        }
        // Unaddressed meters remain silent, as on a shared serial bus.
        if !model.has_meter(&meter) {
            continue;
        }
        let identifier =
            match ApplicationBody::parse(&request.payload, request.control.function, false) {
                Ok(ApplicationBody::ReadRequest { identifiers })
                    if request.control.to_byte() == 0x11 && identifiers.len() == 1 =>
                {
                    Some(identifiers[0])
                }
                _ => None,
            };
        log.record(SimulatorEvent::new(
            ProtocolId::Dlt645,
            SimulatorEventKind::Request,
            format!("Meter {meter} read request"),
        ));
        if model.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(model.delay_ms)).await;
        }
        let value =
            identifier.and_then(|id| model.value(&meter, id.to_u32()).map(|data| (id, data)));
        let (control, payload) = match value {
            Some((id, data)) => (
                ControlCode::slave_response(FunctionCode::ReadData, false),
                [id.encode().as_slice(), &data].concat(),
            ),
            None => (
                ControlCode::slave_response(request.control.function, true),
                vec![2],
            ),
        };
        let response = Frame {
            address: request.address,
            control,
            payload,
        }
        .encode(true);
        if stream.write_all(&response).await.is_err() || stream.flush().await.is_err() {
            break;
        }
        log.record(SimulatorEvent::new(
            ProtocolId::Dlt645,
            SimulatorEventKind::Response,
            format!(
                "Meter {meter}: {}",
                if control.is_error() {
                    "unsupported request or identifier"
                } else {
                    "data returned"
                }
            ),
        ));
    }
}
