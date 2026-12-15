//! Thin, experimental integration of the unchanged IEC 104 release.
mod control;
mod mapping;
mod simulator;
mod worker;
pub use simulator::Iec104Simulator;

use async_trait::async_trait;
use iec104::{
    asdu::Asdu,
    client::{Client, ClientCallback},
    config::{ClientConfig, ProtocolConfig},
    cot::Cot,
    types::{commands::Qoi, CIcNa1, GenericObject, InformationObjects},
    types_id::TypeId,
};
use rustman_iot_api::{
    iec104::{Iec104Control, Iec104LinkState, Iec104OperationState, Iec104Snapshot},
    ConnectionOptions, DataValue, OperationKind, OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};
use worker::Worker;

type Shared = Arc<Mutex<Iec104Snapshot>>;
type Reply = oneshot::Sender<std::result::Result<(), String>>;
enum Work {
    Interrogate(Reply),
    Control(Iec104Control, Reply),
}
struct Pending {
    reply: Reply,
    deadline: tokio::time::Instant,
    confirmed: bool,
    control: Option<Asdu>,
}
enum Incoming {
    Started,
    Data(Asdu),
}
struct Collector {
    incoming: mpsc::Sender<Incoming>,
    failure: watch::Sender<Option<String>>,
}
impl Collector {
    async fn fail(&self, message: String) {
        self.failure.send_replace(Some(message));
        // Public callback backpressure prevents upstream retry until the owner tears down.
        std::future::pending::<()>().await;
    }
}
#[async_trait]
impl ClientCallback for Collector {
    async fn on_new_objects(&self, asdu: Asdu) {
        if self.incoming.try_send(Incoming::Data(asdu)).is_err() {
            self.fail("Telemetry queue overflow; connection closed".into())
                .await;
        }
    }
    async fn on_connection_started(&self) {
        let _ = self.incoming.try_send(Incoming::Started);
    }
    async fn on_error(&self, error: iec104::error::Error) {
        self.fail(format!("IEC 104 link failed: {error}")).await;
    }
    async fn on_reconnecting(&self) {
        self.fail("Link startup failed; automatic reconnect is disabled".into())
            .await;
    }
    async fn on_connection_stopped(&self) {
        self.fail("Peer stopped data transfer; reconnect manually".into())
            .await;
    }
}

pub struct Iec104Connector;
struct Session {
    state: Shared,
    worker: Worker,
    commands: mpsc::Sender<Work>,
    timeout: Duration,
}

pub(crate) fn protocol_config(timeout: Duration) -> ProtocolConfig {
    ProtocolConfig {
        t0: timeout,
        t1: timeout,
        t2: Duration::from_millis(100),
        t3: Duration::from_secs(10),
        k: 12,
        w: 8,
        max_pending_outgoing_asdu: 64,
        originator_address: 0,
    }
}

#[async_trait]
impl ProtocolConnector for Iec104Connector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::Iec104
    }
    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        options
            .endpoint
            .host
            .parse::<std::net::Ipv4Addr>()
            .map_err(|_| RuntimeError::Connection("Use a station IPv4 address".into()))?;
        if options.endpoint.port == 0
            || !(Duration::from_millis(500)..=Duration::from_secs(30)).contains(&options.timeout)
        {
            return Err(RuntimeError::Connection(
                "Port must be 1..65535; timeout must be 500..30000 ms".into(),
            ));
        }
        if options
            .endpoint
            .options
            .keys()
            .any(|k| k != "common_address" && k != "allow_controls")
        {
            return Err(RuntimeError::Connection(
                "Only common_address and allow_controls are supported; TLS and automatic reconnect are unavailable"
                    .into(),
            ));
        }
        let ca = options
            .endpoint
            .options
            .get("common_address")
            .map_or(Ok(1u16), |s| s.parse())
            .map_err(|_| RuntimeError::Connection("Common address must be 1..65534".into()))?;
        if ca == 0 || ca == u16::MAX {
            return Err(RuntimeError::Connection(
                "Common address must be 1..65534".into(),
            ));
        }
        let controls_enabled = match options
            .endpoint
            .options
            .get("allow_controls")
            .map(String::as_str)
        {
            None | Some("false") => false,
            Some("true") => true,
            _ => {
                return Err(RuntimeError::Connection(
                    "allow_controls must be true or false".into(),
                ))
            }
        };
        let state = Arc::new(Mutex::new(Iec104Snapshot {
            controls_enabled,
            ..Default::default()
        }));
        let owned_state = state.clone();
        let (ready, wait) = oneshot::channel();
        let (commands, rx) = mpsc::channel(1);
        let config = ClientConfig {
            address: options.endpoint.host,
            port: options.endpoint.port,
            protocol: protocol_config(options.timeout),
            tls: None,
        };
        let worker = Worker::spawn(async move {
            let result = run_client(config, ca, owned_state.clone(), ready, rx).await;
            let mut state = owned_state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.link = Iec104LinkState::Failed;
            if matches!(
                state.operation,
                Iec104OperationState::Pending | Iec104OperationState::Confirmed
            ) {
                state.operation = Iec104OperationState::UnknownOutcome;
            }
            state.message = result.err().unwrap_or_else(|| "Disconnected".into());
            let message = state.message.clone();
            mapping::event(&mut state, message);
        })
        .map_err(RuntimeError::Connection)?;
        let ready = tokio::time::timeout(options.timeout + Duration::from_millis(250), wait).await;
        if !matches!(ready, Ok(Ok(()))) {
            worker.shutdown().await;
            let message = state.lock().unwrap().message.clone();
            return Err(RuntimeError::Connection(if message.is_empty() {
                "STARTDT confirmation timed out".into()
            } else {
                message
            }));
        }
        Ok(Box::new(Session {
            state,
            worker,
            commands,
            timeout: options.timeout,
        }))
    }
}

async fn run_client(
    config: ClientConfig,
    ca: u16,
    state: Shared,
    ready: oneshot::Sender<()>,
    mut commands: mpsc::Receiver<Work>,
) -> std::result::Result<(), String> {
    let (incoming, mut rx) = mpsc::channel(512);
    let (failure, mut failed) = watch::channel(None);
    let mut client = Client::new(config.clone(), Collector { incoming, failure });
    client.connect().await.map_err(|e| e.to_string())?;
    client.start_receiving().await.map_err(|e| e.to_string())?;
    tokio::select! {
        _ = failed.changed() => return Err(failed.borrow().clone().unwrap_or_else(|| "Link failed".into())),
        event = tokio::time::timeout(config.protocol.t1, rx.recv()) => if !matches!(event, Ok(Some(Incoming::Started))) { return Err("STARTDT confirmation timed out".into()); },
    }
    {
        let mut s = state.lock().unwrap();
        s.link = Iec104LinkState::Connected;
        s.message = "Data transfer started; ready for general interrogation".into();
    }
    let _ = ready.send(());
    let mut pending: Option<Pending> = None;
    // Do not repeatedly reset upstream TESTFR timeout while a peer is silent.
    let mut watchdog = tokio::time::interval(
        (config.protocol.t1 + Duration::from_millis(200)).max(Duration::from_secs(1)),
    );
    loop {
        tokio::select! {
            biased;
            _ = failed.changed() => return Err(failed.borrow().clone().unwrap_or_else(|| "Link failed".into())),
            () = async {
                if let Some(work) = &pending { tokio::time::sleep_until(work.deadline).await; }
                else { std::future::pending::<()>().await; }
            } => {
                let work = pending.take().unwrap();
                let mut snapshot = state.lock().unwrap();
                if work.control.is_some() {
                    control::expired(&mut snapshot, work.confirmed);
                    snapshot.link = Iec104LinkState::Failed;
                    let _ = work.reply.send(Ok(()));
                    return Err(snapshot.message.clone());
                }
                snapshot.operation = Iec104OperationState::TimedOut;
                return Err("General interrogation timed out; partial values are retained as stale".into());
            },
            event = rx.recv() => {
                let Some(Incoming::Data(asdu)) = event else { return Err("Upstream receiver stopped".into()); };
                { let mut s = state.lock().unwrap(); mapping::receive(&mut s, &asdu, ca)?;
                    if s.received_asdus >= 10_000 { return Err("Experimental session limit reached (10000 ASDUs); reconnect manually".into()); }
                }
                if let Some(work) = &mut pending {
                    if let Some(request) = &work.control {
                        if control::matches(request, &asdu) && matches!(asdu.cot, Cot::ActivationConfirmation | Cot::ActivationTermination) {
                            if asdu.negative {
                                let mut s = state.lock().unwrap(); s.operation = Iec104OperationState::Rejected; s.message = "Station rejected the control".into();
                                let _ = pending.take().unwrap().reply.send(Ok(()));
                            } else if asdu.cot == Cot::ActivationConfirmation {
                                work.confirmed = true;
                                let mut s = state.lock().unwrap(); s.operation = Iec104OperationState::Confirmed; s.message = "Control confirmed; waiting for termination".into();
                            } else {
                                if !work.confirmed { return Err("Control terminated without matching activation confirmation; outcome unknown".into()); }
                                let mut s = state.lock().unwrap(); s.operation = Iec104OperationState::Completed; s.message = "Control activation terminated; read back to verify the process value".into();
                                let _ = pending.take().unwrap().reply.send(Ok(()));
                            }
                        }
                        continue;
                    }
                }
                let valid_gi = asdu.address_field == ca && !asdu.test && asdu.originator_address == 0
                    && matches!(&asdu.information_objects, InformationObjects::CIcNa1(v) if v.len() == 1 && v[0].address == 0 && v[0].object.qoi == Qoi::Global);
                if valid_gi && pending.as_ref().is_some_and(|work| work.control.is_none()) {
                    if asdu.negative { state.lock().unwrap().operation = Iec104OperationState::Rejected; return Err("Station rejected general interrogation".into()); }
                    if asdu.cot == Cot::ActivationConfirmation { pending.as_mut().unwrap().confirmed = true; state.lock().unwrap().operation = Iec104OperationState::Confirmed; }
                    if asdu.cot == Cot::ActivationTermination {
                        let work = pending.take().unwrap();
                        if !work.confirmed { return Err("Interrogation terminated without activation confirmation".into()); }
                        { let mut s = state.lock().unwrap(); s.message = "General interrogation completed".into(); s.operation = Iec104OperationState::Completed; }
                        let _ = work.reply.send(Ok(()));
                    }
                }
            },
            Some(work) = commands.recv(), if pending.is_none() => {
                let (reply, command) = match work { Work::Interrogate(reply) => (reply, None), Work::Control(command, reply) => (reply, Some(command)) };
                let mut request = Asdu { type_id: TypeId::C_IC_NA_1, cot: Cot::Activation,
                    originator_address: 0, address_field: ca, sequence: false, test: false, negative: false,
                    information_objects: InformationObjects::CIcNa1(vec![GenericObject { address: 0, object: CIcNa1 { qoi: Qoi::Global } }]) };
                if let Some(command) = &command { request = control::request(command, ca); }
                let control = command.map(|_| request.clone());
                { let mut s = state.lock().unwrap(); s.message = if control.is_some() { "Control pending" } else { "General interrogation pending" }.into(); s.operation = Iec104OperationState::Pending; }
                tokio::time::timeout(config.protocol.t1, client.send_asdu(request)).await
                    .map_err(|_| "Interrogation queue timed out")?.map_err(|e| e.to_string())?;
                pending = Some(Pending { reply, deadline: tokio::time::Instant::now() + config.protocol.t1, confirmed: false, control });
            },
            _ = watchdog.tick() => {
                // A failed detached upstream task closes its command receiver. Detect it visibly.
                client.send_test_frame().await.map_err(|e| format!("Upstream receiver unavailable: {e}"))?;
            },
        }
    }
}

#[async_trait]
impl ProtocolSession for Session {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::Iec104
    }
    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        if request.target == "iec104:control" {
            return self.execute_control(request).await;
        }
        if request.operation != OperationKind::Read
            || request.value.is_some()
            || request.quantity.is_some()
            || !request.options.is_empty()
        {
            return Err(RuntimeError::Operation("IEC 104 supports only snapshot and general interrogation; control commands are disabled".into()));
        }
        match request.target.as_str() {
            "iec104:snapshot" => {}
            "iec104:interrogate" => {
                if !self.state.lock().unwrap().connected() {
                    return Err(RuntimeError::Connection(
                        "Reconnect before interrogation".into(),
                    ));
                }
                let (reply, wait) = oneshot::channel();
                self.commands
                    .try_send(Work::Interrogate(reply))
                    .map_err(|e| RuntimeError::Operation(e.to_string()))?;
                if !matches!(
                    tokio::time::timeout(self.timeout + Duration::from_secs(2), wait).await,
                    Ok(Ok(Ok(())))
                ) {
                    self.worker.shutdown().await;
                    let mut s = self.state.lock().unwrap();
                    s.link = Iec104LinkState::Failed;
                    if matches!(
                        s.operation,
                        Iec104OperationState::Pending | Iec104OperationState::Confirmed
                    ) {
                        s.operation = Iec104OperationState::UnknownOutcome;
                        s.message = "General interrogation failed or timed out".into();
                    }
                    return Err(RuntimeError::Operation(s.message.clone()));
                }
            }
            _ => {
                return Err(RuntimeError::Operation(
                    "Unsupported IEC 104 operation".into(),
                ))
            }
        }
        Ok(OperationResponse {
            value: self
                .state
                .lock()
                .unwrap()
                .to_value()
                .map_err(RuntimeError::Operation)?,
            diagnostics: vec![],
        })
    }
    async fn disconnect(&mut self) -> Result<()> {
        self.worker.shutdown().await;
        let mut s = self.state.lock().unwrap();
        s.link = Iec104LinkState::Disconnected;
        s.message = "Disconnected; values are stale".into();
        Ok(())
    }
}

impl Session {
    async fn execute_control(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        if request.operation != OperationKind::Write
            || request.quantity.is_some()
            || !request.options.is_empty()
        {
            return Err(RuntimeError::Operation(
                "Invalid direct-control request".into(),
            ));
        }
        let Some(DataValue::Text(json)) = request.value else {
            return Err(RuntimeError::Operation(
                "Control definition required".into(),
            ));
        };
        let control: Iec104Control =
            serde_json::from_str(&json).map_err(|e| RuntimeError::Operation(e.to_string()))?;
        control.validate().map_err(RuntimeError::Operation)?;
        {
            let s = self.state.lock().unwrap();
            if !s.connected() || !s.controls_enabled {
                return Err(RuntimeError::Operation(
                    "Connect with controls explicitly enabled before sending a direct command"
                        .into(),
                ));
            }
        }
        let (reply, wait) = oneshot::channel();
        self.commands
            .try_send(Work::Control(control, reply))
            .map_err(|e| RuntimeError::Operation(e.to_string()))?;
        if !matches!(
            tokio::time::timeout(self.timeout + Duration::from_secs(2), wait).await,
            Ok(Ok(Ok(())))
        ) {
            self.worker.shutdown().await;
            let mut state = self.state.lock().unwrap();
            state.link = Iec104LinkState::Failed;
            if matches!(
                state.operation,
                Iec104OperationState::Idle
                    | Iec104OperationState::Pending
                    | Iec104OperationState::Confirmed
            ) {
                state.operation = Iec104OperationState::UnknownOutcome;
                state.message =
                    "Control transport ended; outcome unknown. Never replay automatically.".into();
            }
        }
        Ok(OperationResponse {
            value: self
                .state
                .lock()
                .unwrap()
                .to_value()
                .map_err(RuntimeError::Operation)?,
            diagnostics: vec![],
        })
    }
}
