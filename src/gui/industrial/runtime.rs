mod scope;
pub use scope::IndustrialOwner;
use scope::{EventSender, QueuedCommand, Revisions};
mod point_lists;
mod batch_write;
mod point_recovery;
mod opcua_recovery;
mod iec104;
mod simulators;
mod simulation;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use rustman_iot_api::{
    BackendCommand, BackendResult, ConnectionOptions, DataValue, DiagnosticEvent, Endpoint,
    OperationKind, OperationRequest, ProtocolId, SessionId, SimulatorDataPoint, SimulatorDevice,
    SimulatorEvent, SimulatorInfo, SimulatorProfile,
};
use rustman_iot_client::ChildBackendClient;
use tokio::sync::mpsc;

#[derive(Clone, Debug)]
pub enum IndustrialCommand {
    WriteBatch {
        plan: rustman_iot_application::batch_write::WritePlan,
        run_id: String,
        cancel: tokio_util::sync::CancellationToken,
    },
    WatchSimulation(bool),
    RefreshSimulation { simulator_id: String },
    ControlSimulation { simulator_id: String, control: rustman_iot_api::simulation::SimulationControl },
    ConfigureMonitorRecovery(bool),
    ConfigurePointRecovery(bool),
    ConnectIec104 { run_id: String, options: ConnectionOptions },
    Iec104Workspace { run_id: String, command: rustman_iot_api::iec104::Iec104Command },
    StartIec104Simulator { profile: SimulatorProfile },
    StartDlt645Simulator { profile: SimulatorProfile },
    BacnetWorkspace {
        run_id: String,
        command: rustman_iot_api::bacnet::BacnetCommand,
    },
    WritePoint {
        protocol: ProtocolId,
        run_id: String,
        preview: rustman_iot_application::PointWritePreview,
        cancel: tokio_util::sync::CancellationToken,
    },
    ReadPointList {
        list: rustman_iot_application::PointList,
        run_id: String,
        repeat: bool,
        cancel: tokio_util::sync::CancellationToken,
    },
    StartModbusSimulator {
        serial: Option<rustman_iot_api::SerialSettings>,
        bind: String,
        memory_size: u64,
        response_delay_ms: u64,
        reject_every: Option<u64>,
        devices: Vec<SimulatorDevice>,
        points: Vec<SimulatorDataPoint>,
    },
    StartOpcUaSimulator {
        bind: String,
        endpoint_path: String,
        devices: Vec<SimulatorDevice>,
        points: Vec<SimulatorDataPoint>,
    },
    StartEthernetIpSimulator {
        bind: String,
        devices: Vec<SimulatorDevice>,
        points: Vec<SimulatorDataPoint>,
    },
    StartBacnetIpSimulator {
        bind: String,
        device_instance: u32,
        devices: Vec<SimulatorDevice>,
        points: Vec<SimulatorDataPoint>,
    },
    StartSiemensS7Simulator {
        bind: String,
        memory_size: u64,
        max_connections: u64,
        devices: Vec<SimulatorDevice>,
        points: Vec<SimulatorDataPoint>,
    },
    StartOmronFinsSimulator {
        bind: String,
        memory_words: u64,
        max_connections: u64,
        server_node: u8,
        devices: Vec<SimulatorDevice>,
        points: Vec<SimulatorDataPoint>,
    },
    StartMitsubishiMcSimulator {
        bind: String,
        memory_points: u64,
        max_connections: u64,
        devices: Vec<SimulatorDevice>,
        points: Vec<SimulatorDataPoint>,
    },
    StopSimulator,
    ConnectModbus {
        serial: Option<rustman_iot_api::SerialSettings>,
        host: String,
        port: u16,
        unit_id: u8,
        timeout: Duration,
    },
    ConnectOpcUa {
        host: String,
        port: u16,
        endpoint_path: String,
        security: BTreeMap<String, String>,
        username: String,
        password: String,
        timeout: Duration,
    },
    ConnectEthernetIp {
        host: String,
        port: u16,
        timeout: Duration,
    },
    ConnectBacnetIp {
        host: String,
        port: u16,
        local_interface: String,
        local_port: u16,
        timeout: Duration,
    },
    ConnectSiemensS7 {
        host: String,
        port: u16,
        rack: u16,
        slot: u16,
        connection_type: u16,
        timeout: Duration,
    },
    ConnectOmronFins {
        host: String,
        port: u16,
        source_node: u8,
        destination_node: u8,
        unit: u8,
        word_order: String,
        timeout: Duration,
    },
    ConnectMitsubishiMc {
        host: String,
        port: u16,
        plc_profile: String,
        frame: String,
        network: u8,
        station: u8,
        module_io: u16,
        multidrop: u8,
        timeout: Duration,
    },
    Disconnect,
    ReadModbus {
        target: String,
        quantity: u16,
    },
    WriteModbus {
        target: String,
        values: Vec<u16>,
    },
    InspectOpcUa {
        request: OperationRequest,
    },
    WriteOpcUa {
        node_id: String,
        value: DataValue,
        data_type: String,
    },
    ReadEthernetIp {
        tag: String,
    },
    WriteEthernetIp {
        tag: String,
        value: DataValue,
        data_type: String,
    },
    ReadBacnetIp {
        target: String,
    },
    WriteBacnetIp {
        target: String,
        value: DataValue,
        data_type: String,
        priority: u8,
    },
    ReadSiemensS7 {
        target: String,
        quantity: u32,
        data_type: String,
    },
    WriteSiemensS7 {
        target: String,
        value: DataValue,
        data_type: String,
    },
    ReadOmronFins {
        target: String,
        quantity: u32,
        data_type: String,
        word_order: String,
    },
    WriteOmronFins {
        target: String,
        value: DataValue,
        data_type: String,
        word_order: String,
    },
    ReadMitsubishiMc {
        target: String,
        quantity: u32,
        data_type: String,
    },
    WriteMitsubishiMc {
        target: String,
        value: DataValue,
        data_type: String,
    },
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum IndustrialEvent {
    BatchWriteProgress { run_id: String, report: rustman_iot_application::batch_write::WriteReport },
    Scoped { owner: IndustrialOwner, revision: u64, event: Box<IndustrialEvent> },
    SimulationSnapshot { simulator_id: String, snapshot: rustman_iot_api::simulation::SimulationSnapshot },
    SimulationUnavailable { simulator_id: String, message: String, retryable: bool },
    SimulationControlled { simulator_id: String, result: Result<rustman_iot_api::simulation::SimulationControlResult, String> },
    MonitorRecovery { status: rustman_iot_application::MonitorRecoveryStatus, message: String },
    MonitorGroupFailed { generation: u64, name: String, message: String },
    Iec104Workspace { run_id: String, result: Result<rustman_iot_api::iec104::Iec104Snapshot, String> },
    BacnetWorkspace {
        run_id: String,
        result: Result<rustman_iot_api::bacnet::BacnetReply, String>,
    },
    PointWriteFinished { run_id: String, message: String },
    PointRecovery { run_id: String, status: rustman_iot_application::read_recovery::ReadRecoveryStatus, message: String },
    PointConnection { run_id: String, protocol: ProtocolId, connected: bool },
    PointValues {
        run_id: String,
        list_id: String,
        samples: point_lists::PointSamples,
        finished: bool,
    },
    BackendStarted {
        path: PathBuf,
    },
    SimulatorStarted(SimulatorInfo),
    SimulatorStopped {
        protocol: ProtocolId,
    },
    ConnectionChanged {
        protocol: ProtocolId,
        connected: bool,
    },
    OperationStarted {
        description: String,
    },
    OperationCompleted {
        monitor_generation: Option<u64>,
        description: String,
        value: DataValue,
        diagnostics: Vec<DiagnosticEvent>,
    },
    MonitorValues {
        generation: u64,
        value: DataValue,
    },
    MonitorSession {
        generation: u64,
    },
    MonitorStopped {
        generation: u64,
        name: String,
    },
    SimulatorTraffic { simulator_id: String, event: SimulatorEvent },
    Error {
        message: String,
    },
}

#[derive(Clone)]
pub struct IndustrialRuntimeHandle {
    command_tx: mpsc::Sender<QueuedCommand>,
    revisions: Revisions,
    recovery_revision: std::sync::Arc<std::sync::atomic::AtomicU64>,
    stop: tokio_util::sync::CancellationToken,
    completion: tokio::sync::watch::Receiver<Option<Result<(), String>>>,
}

impl IndustrialRuntimeHandle {
    pub fn client_revision(&self) -> u64 { self.revisions.current(IndustrialOwner::Client) }
    pub fn accepts_event(&self, owner: IndustrialOwner, revision: u64) -> bool {
        !self.stop.is_cancelled() && self.revisions.current(owner) == revision
    }
    pub async fn shutdown(&self) -> Result<(), String> {
        self.stop.cancel();
        let mut completion = self.completion.clone();
        let result = completion
            .wait_for(|result| result.is_some())
            .await
            .map_err(|_| "Industrial shutdown was not acknowledged".to_string())?
            .clone()
            .expect("completion is present");
        result
    }

    pub fn send(&self, command: IndustrialCommand) -> Result<(), String> {
        if matches!(command, IndustrialCommand::Shutdown) {
            self.stop.cancel();
            return Ok(());
        }
        if self.stop.is_cancelled() {
            return Err("Industrial runtime is shutting down".into());
        }
        let permit = self.command_tx.try_reserve().map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => "Industrial backend command queue is busy".to_string(),
            mpsc::error::TrySendError::Closed(_) => "Industrial backend runtime is unavailable".to_string(),
        })?;
        if opcua_recovery::interrupts(&command) {
            self.recovery_revision.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        let (owner, revision) = self.revisions.admit(&command);
        permit.send(QueuedCommand { command, owner, revision });
        Ok(())
    }
}

pub struct IndustrialEventStream {
    event_rx: mpsc::Receiver<IndustrialEvent>,
}

impl IndustrialEventStream {
    pub async fn recv_scoped(&mut self) -> Option<IndustrialEvent> {
        self.event_rx.recv().await
    }

}

pub fn spawn_industrial_runtime() -> (IndustrialRuntimeHandle, IndustrialEventStream) {
    const COMMAND_CAPACITY: usize = 64;
    const EVENT_CAPACITY: usize = 256;
    let (command_tx, command_rx) = mpsc::channel(COMMAND_CAPACITY);
    let (event_tx, event_rx) = mpsc::channel(EVENT_CAPACITY);
    let stop = tokio_util::sync::CancellationToken::new();
    let (complete, completion) = tokio::sync::watch::channel(None);
    let recovery_revision = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let revisions = Revisions::default();
    tokio::spawn(run_industrial_runtime(
        command_rx,
        event_tx,
        stop.clone(),
        complete,
        recovery_revision.clone(),
        revisions.clone(),
    ));
    (
        IndustrialRuntimeHandle {
            command_tx,
            revisions,
            recovery_revision,
            stop,
            completion,
        },
        IndustrialEventStream { event_rx },
    )
}

struct RuntimeState {
    client_revision: u64,
    service_revision: u64,
    simulation_visible: bool,
    simulation_poll_failed: bool,
    recovery: opcua_recovery::Recovery,
    points: Option<point_lists::PointTask>,
    point_recovery_enabled: bool,
    modbus_tcp_options: Option<ConnectionOptions>,
    revisions: Revisions,
    client: Option<ChildBackendClient>,
    supported_protocols: Vec<ProtocolId>,
    simulator_id: Option<String>,
    simulator_protocol: Option<ProtocolId>,
    simulator_event_cursor: u64,
    simulator_event_polling: bool,
    session_id: Option<SessionId>,
    session_protocol: Option<ProtocolId>,
    monitor_groups: std::collections::BTreeSet<String>,
    monitor_generation: u64,
}

impl RuntimeState {
    fn new() -> Self {
        Self {
            client_revision: 0,
            service_revision: 0,
            simulation_visible: false,
            simulation_poll_failed: false,
            recovery: opcua_recovery::Recovery::default(),
            client: None,
            supported_protocols: Vec::new(),
            simulator_id: None,
            simulator_protocol: None,
            simulator_event_cursor: 0,
            simulator_event_polling: false,
            session_id: None,
            session_protocol: None,
            monitor_groups: Default::default(),
            monitor_generation: 0,
            points: None,
            point_recovery_enabled: false,
            modbus_tcp_options: None,
            revisions: Revisions::default(),
        }
    }

    async fn ensure_client(
        &mut self,
        events: &EventSender,
    ) -> Result<(), String> {
        if self.client.is_some() {
            return Ok(());
        }
        let path = resolve_backend_path().ok_or_else(|| {
            "rustman-iotd was not found; build it with `cargo build --manifest-path rustman-iot/Cargo.toml -p rustman-iotd` or set RUSTMAN_IOTD_PATH".to_string()
        })?;
        self.client = Some(ChildBackendClient::spawn(&path).map_err(|error| error.to_string())?);
        let protocols = self
            .client
            .as_mut()
            .expect("client was installed")
            .request(BackendCommand::ListProtocols)
            .await
            .map_err(|error| error.to_string())?;
        self.supported_protocols = match protocols {
            BackendResult::Protocols(protocols) => protocols,
            _ => return Err("rustman-iotd returned an invalid protocol list".to_string()),
        };
        let _ = events.send(IndustrialEvent::BackendStarted { path }).await;
        Ok(())
    }

    fn ensure_protocol(&self, protocol: &ProtocolId) -> Result<(), String> {
        if self.supported_protocols.contains(protocol) {
            Ok(())
        } else {
            Err(format!("rustman-iotd does not expose {protocol}"))
        }
    }

    fn track_started_simulator(&mut self, simulator: &SimulatorInfo) {
        self.simulation_poll_failed = false;
        self.simulator_event_cursor = 0;
        self.simulator_event_polling = true;
        self.simulator_id = Some(simulator.id.clone());
        self.simulator_protocol = Some(simulator.protocol.clone());
    }

    async fn request(&mut self, command: BackendCommand) -> Result<BackendResult, String> {
        self.client.as_mut()
            .ok_or_else(|| "Industrial backend is not running".to_string())?
            .request(command).await.map_err(|error| error.to_string())
    }

    async fn disconnect(&mut self, events: &EventSender) -> Result<(), String> {
        self.stop_points();
        self.modbus_tcp_options = None;
        let had_recovery = self.recovery.policy.pending() || self.recovery.options.is_some();
        self.recovery.reset();
        self.monitor_groups.clear();
        if had_recovery { self.recovery_status(events, "Disconnected; monitoring recovery intent cleared.").await; }
        let Some(session_id) = self.session_id.take() else {
            return Ok(());
        };
        let protocol = self.session_protocol.take().ok_or_else(|| {
            "Industrial runtime lost the protocol for the active session".to_string()
        })?;
        let result = self
            .request(BackendCommand::Disconnect { session_id })
            .await;
        // Local ownership has ended even when the peer cannot confirm cleanup.
        let _ = events
            .send(IndustrialEvent::ConnectionChanged {
                protocol,
                connected: false,
            })
            .await;
        match result? {
            BackendResult::Disconnected => Ok(()),
            _ => Err("rustman-iotd returned an invalid disconnect result".into()),
        }
    }

    async fn stop_simulator(
        &mut self,
        events: &EventSender,
    ) -> Result<(), String> {
        let Some(simulator_id) = self.simulator_id.clone() else {
            return Ok(());
        };
        let protocol = self.simulator_protocol.clone().ok_or_else(|| {
            "Industrial runtime lost the protocol for the active simulator".to_string()
        })?;
        match self
            .request(BackendCommand::StopSimulator { simulator_id })
            .await?
        {
            BackendResult::SimulatorStopped => {
                self.simulator_id = None;
                self.simulator_protocol = None;
                self.simulator_event_cursor = 0;
                self.simulator_event_polling = false;
                let _ = events
                    .send(IndustrialEvent::SimulatorStopped { protocol })
                    .await;
                Ok(())
            }
            _ => Err("rustman-iotd returned an invalid simulator result".to_string()),
        }
    }

    async fn poll_simulator_events(
        &mut self,
        events: &EventSender,
    ) -> Result<(), String> {
        let Some(simulator_id) = self.simulator_id.clone() else {
            return Ok(());
        };
        let result = self
            .request(BackendCommand::ListSimulatorEvents {
                simulator_id: simulator_id.clone(),
                after_sequence: self.simulator_event_cursor,
                limit: 100,
            })
            .await?;
        let BackendResult::SimulatorEvents(traffic) = result else {
            return Err("rustman-iotd returned an invalid simulator event result".to_string());
        };
        for event in traffic {
            self.simulator_event_cursor = self.simulator_event_cursor.max(event.sequence);
            let _ = events.send(IndustrialEvent::SimulatorTraffic { simulator_id: simulator_id.clone(), event }).await;
        }
        Ok(())
    }
}

async fn run_industrial_runtime(
    mut commands: mpsc::Receiver<QueuedCommand>,
    events: mpsc::Sender<IndustrialEvent>,
    stop: tokio_util::sync::CancellationToken,
    complete: tokio::sync::watch::Sender<Option<Result<(), String>>>,
    recovery_revision: std::sync::Arc<std::sync::atomic::AtomicU64>,
    revisions: Revisions,
) {
    let mut state = RuntimeState::new();
    state.recovery.revision = recovery_revision;
    state.revisions = revisions;
    let mut event_poll = tokio::time::interval(Duration::from_millis(250));
    event_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut monitor_poll = tokio::time::interval(Duration::from_millis(250));
    monitor_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut point_poll = tokio::time::interval(Duration::from_millis(25));
    point_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let work = async {
        loop {
            tokio::select! {
                biased;
                command = commands.recv() => {
                    let Some(QueuedCommand { command, owner, revision }) = command else {
                        break;
                    };
                    match owner { IndustrialOwner::Client => state.client_revision = revision, IndustrialOwner::Service => state.service_revision = revision }
                    let events = EventSender::scoped(&events, owner, revision);
                    let should_shutdown = matches!(command, IndustrialCommand::Shutdown);
                    let write_run = match &command {
                        IndustrialCommand::WritePoint { run_id, .. } => Some(run_id.clone()),
                        _ => None,
                    };
                    let batch = match &command {
                        IndustrialCommand::WriteBatch { plan, run_id, .. } => Some((plan.clone(), run_id.clone())),
                        _ => None,
                    };
                    let result = handle_command(&mut state, command, &events).await;
                    if let Err(message) = result {
                        // Admission failures must terminate the same write that owns the UI lock.
                        let event = if let Some((plan, run_id)) = batch {
                            let mut sequence = rustman_iot_application::batch_write::WriteSequence::new(plan);
                            sequence.next_request(true);
                            let mut report = sequence.report();
                            report.reason = format!("Rejected before dispatch: {message}");
                            IndustrialEvent::BatchWriteProgress { run_id, report }
                        } else { match write_run {
                            Some(run_id) => IndustrialEvent::PointWriteFinished {
                                run_id,
                                message: format!("Write rejected before dispatch; no write was sent: {message}"),
                            },
                            None => IndustrialEvent::Error { message },
                        }};
                        let _ = events.send(event).await;
                    }
                    if should_shutdown {
                        break;
                    }
                }
                _ = point_poll.tick(), if state.points.is_some() || state.recovery.due.is_some() => {
                    let events = EventSender::scoped(&events, IndustrialOwner::Client, state.client_revision);
                    if state.recovery.due.is_some_and(|due| due <= tokio::time::Instant::now()) {
                        state.restore_monitors(&events).await;
                    }
                    if state.points.is_some() { state.poll_points(&events).await; }
                }
                _ = monitor_poll.tick(), if !state.monitor_groups.is_empty() => {
                    let events = EventSender::scoped(&events, IndustrialOwner::Client, state.client_revision);
                    state.poll_opcua(&events).await;
                }
                _ = event_poll.tick(), if state.simulator_id.is_some() && state.simulator_event_polling => {
                    let events = EventSender::scoped(&events, IndustrialOwner::Service, state.service_revision);
                    state.poll_simulation(&events).await;
                    if let Err(message) = state.poll_simulator_events(&events).await {
                        state.simulator_event_polling = false;
                        let _ = events.send(IndustrialEvent::Error { message }).await;
                    }
                }
            }
        }
    };
    tokio::select! { biased; _ = stop.cancelled() => {}, _ = events.closed() => {}, _ = work => {} }
    stop.cancel();
    commands.close();
    let result = match state.client.take() {
        Some(client) => client.shutdown().await.map_err(|error| error.to_string()),
        None => Ok(()),
    };
    complete.send_replace(Some(result));
}

async fn handle_command(
    state: &mut RuntimeState,
    command: IndustrialCommand,
    events: &EventSender,
) -> Result<(), String> {
    if let IndustrialCommand::WatchSimulation(visible) = command {
        state.simulation_visible = visible;
        state.simulation_poll_failed = false;
        return Ok(());
    }
    if let IndustrialCommand::RefreshSimulation { simulator_id } = &command {
        if state.simulator_id.as_ref() != Some(simulator_id) { return Ok(()); }
        state.simulation_poll_failed = false;
        state.poll_simulation(events).await;
        return Ok(());
    }
    if let IndustrialCommand::ControlSimulation { simulator_id, control } = command {
        state.control_simulation(simulator_id, control, events).await;
        return Ok(());
    }
    if matches!(command, IndustrialCommand::Shutdown) {
        let _ = state.disconnect(events).await;
        let _ = state.stop_simulator(events).await;
        if let Some(client) = state.client.take() {
            client.shutdown().await.map_err(|error| error.to_string())?;
        }
        return Ok(());
    }

    if let IndustrialCommand::ConfigureMonitorRecovery(enabled) = command {
        state.configure_monitor_recovery(enabled, events).await;
        return Ok(());
    }
    if let IndustrialCommand::ConfigurePointRecovery(enabled) = command {
        state.point_recovery_enabled = enabled;
        if !enabled { state.stop_points(); }
        return Ok(());
    }
    if let IndustrialCommand::InspectOpcUa { ref request } = command {
        if request.operation == OperationKind::Unsubscribe {
            let name = rustman_iot_api::monitor_group_name(request)?;
            state.recovery.policy.forget(&name);
            if !state.recovery.policy.pending() { state.recovery.due = None; }
            if state.session_id.is_none() {
                let _ = events.send(IndustrialEvent::MonitorStopped { name, generation: state.monitor_generation }).await;
                state.recovery_status(events, "Group removed from pending recovery.").await;
                return Ok(());
            }
        }
    }
    if state.recovery.policy.pending() && command.owner() == IndustrialOwner::Client && !matches!(&command,
        IndustrialCommand::Disconnect | IndustrialCommand::StopSimulator |
        IndustrialCommand::StartOpcUaSimulator { .. } |
        IndustrialCommand::InspectOpcUa { request: OperationRequest { operation: OperationKind::Unsubscribe, .. } }
    ) {
        return Err("Cancel monitoring recovery before starting another operation".into());
    }
    if let Err(error) = state.ensure_client(events).await {
        if let IndustrialCommand::ConnectIec104 { run_id, .. } | IndustrialCommand::Iec104Workspace { run_id, .. } = &command {
            let _ = events.send(IndustrialEvent::Iec104Workspace { run_id: run_id.clone(), result: Err(error) }).await;
            return Ok(());
        }
        return Err(error);
    }
    match command {
        IndustrialCommand::WatchSimulation(_) | IndustrialCommand::RefreshSimulation { .. } | IndustrialCommand::ControlSimulation { .. } => unreachable!("handled before connection admission"),
        IndustrialCommand::ConfigureMonitorRecovery(_) | IndustrialCommand::ConfigurePointRecovery(_) => unreachable!("handled before backend admission"),
        IndustrialCommand::ConnectIec104 { run_id, options } => {
            if let Err(error) = iec104::connect(state, events, options).await {
                let _ = events.send(IndustrialEvent::Iec104Workspace { run_id, result: Err(error) }).await;
            }
            Ok(())
        },
        IndustrialCommand::Iec104Workspace { run_id, command } => {
            iec104::execute(state, events, run_id, command).await; Ok(())
        },
        IndustrialCommand::StartIec104Simulator { profile } | IndustrialCommand::StartDlt645Simulator { profile } => simulators::start_configured(state, events, profile).await,
        IndustrialCommand::WritePoint { protocol, run_id, preview, cancel } => {
            state.write_point(protocol, run_id, preview, cancel, events).await;
            Ok(())
        }
        IndustrialCommand::WriteBatch { plan, run_id, cancel } => {
            state.write_batch(plan, run_id, cancel, events).await
        }
        IndustrialCommand::ReadPointList { list, run_id, repeat, cancel } => {
            state.start_points(list, run_id, repeat, cancel)
        }
        IndustrialCommand::StartModbusSimulator {
            serial,
            bind,
            memory_size,
            response_delay_ms,
            reject_every,
            devices,
            points,
        } => {
            if state.simulator_id.is_some() {
                return Err("Stop the active industrial simulator before starting another".into());
            }
            let protocol = if serial.is_some() {
                ProtocolId::ModbusRtu
            } else {
                ProtocolId::ModbusTcp
            };
            state.ensure_protocol(&protocol)?;
            let mut options = BTreeMap::from([
                ("memory_size".to_string(), DataValue::Unsigned(memory_size)),
                (
                    "response_delay_ms".to_string(),
                    DataValue::Unsigned(response_delay_ms),
                ),
            ]);
            if let Some(reject_every) = reject_every {
                options.insert(
                    "reject_every".to_string(),
                    DataValue::Unsigned(reject_every),
                );
            }
            let bind = if let Some(serial) = serial {
                options.extend(
                    serial
                        .options()
                        .into_iter()
                        .map(|(key, value)| (key, DataValue::Text(value))),
                );
                serial.device
            } else {
                bind
            };
            match state
                .request(BackendCommand::StartConfiguredSimulator {
                    profile: SimulatorProfile {
                        protocol,
                        bind,
                        options,
                        devices,
                        points,
                    },
                })
                .await?
            {
                BackendResult::SimulatorStarted(info) => {
                    state.track_started_simulator(&info);
                    let _ = events.send(IndustrialEvent::SimulatorStarted(info)).await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid simulator result".to_string()),
            }
        }
        IndustrialCommand::StartOpcUaSimulator {
            bind,
            endpoint_path,
            devices,
            points,
        } => {
            if state.simulator_id.is_some() {
                return Err("Stop the active industrial simulator before starting another".into());
            }
            state.ensure_protocol(&ProtocolId::OpcUa)?;
            match state
                .request(BackendCommand::StartConfiguredSimulator {
                    profile: SimulatorProfile {
                        protocol: ProtocolId::OpcUa,
                        bind,
                        options: BTreeMap::from([
                            ("endpoint_path".into(), DataValue::Text(endpoint_path)),
                        ]),
                        devices,
                        points,
                    },
                })
                .await?
            {
                BackendResult::SimulatorStarted(info) => {
                    state.track_started_simulator(&info);
                    let _ = events.send(IndustrialEvent::SimulatorStarted(info)).await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid simulator result".to_string()),
            }
        }
        IndustrialCommand::StartEthernetIpSimulator {
            bind,
            devices,
            points,
        } => {
            if state.simulator_id.is_some() {
                return Err("Stop the active industrial simulator before starting another".into());
            }
            state.ensure_protocol(&ProtocolId::EthernetIp)?;
            match state
                .request(BackendCommand::StartConfiguredSimulator {
                    profile: SimulatorProfile {
                        protocol: ProtocolId::EthernetIp,
                        bind,
                        options: BTreeMap::new(),
                        devices,
                        points,
                    },
                })
                .await?
            {
                BackendResult::SimulatorStarted(info) => {
                    state.track_started_simulator(&info);
                    let _ = events.send(IndustrialEvent::SimulatorStarted(info)).await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid simulator result".to_string()),
            }
        }
        IndustrialCommand::StartBacnetIpSimulator {
            bind,
            device_instance,
            devices,
            points,
        } => {
            if state.simulator_id.is_some() {
                return Err("Stop the active industrial simulator before starting another".into());
            }
            state.ensure_protocol(&ProtocolId::BacnetIp)?;
            match state
                .request(BackendCommand::StartConfiguredSimulator {
                    profile: SimulatorProfile {
                        protocol: ProtocolId::BacnetIp,
                        bind,
                        options: BTreeMap::from([(
                            "device_instance".into(),
                            DataValue::Unsigned(u64::from(device_instance)),
                        )]),
                        devices,
                        points,
                    },
                })
                .await?
            {
                BackendResult::SimulatorStarted(info) => {
                    state.track_started_simulator(&info);
                    let _ = events.send(IndustrialEvent::SimulatorStarted(info)).await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid simulator result".to_string()),
            }
        }
        IndustrialCommand::StartSiemensS7Simulator {
            bind,
            memory_size,
            max_connections,
            devices,
            points,
        } => {
            if state.simulator_id.is_some() {
                return Err("Stop the active industrial simulator before starting another".into());
            }
            state.ensure_protocol(&ProtocolId::SiemensS7)?;
            match state
                .request(BackendCommand::StartConfiguredSimulator {
                    profile: SimulatorProfile {
                        protocol: ProtocolId::SiemensS7,
                        bind,
                        options: BTreeMap::from([
                            ("memory_size".into(), DataValue::Unsigned(memory_size)),
                            (
                                "max_connections".into(),
                                DataValue::Unsigned(max_connections),
                            ),
                        ]),
                        devices,
                        points,
                    },
                })
                .await?
            {
                BackendResult::SimulatorStarted(info) => {
                    state.track_started_simulator(&info);
                    let _ = events.send(IndustrialEvent::SimulatorStarted(info)).await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid simulator result".to_string()),
            }
        }
        IndustrialCommand::StartOmronFinsSimulator {
            bind,
            memory_words,
            max_connections,
            server_node,
            devices,
            points,
        } => {
            if state.simulator_id.is_some() {
                return Err("Stop the active industrial simulator before starting another".into());
            }
            state.ensure_protocol(&ProtocolId::OmronFins)?;
            match state
                .request(BackendCommand::StartConfiguredSimulator {
                    profile: SimulatorProfile {
                        protocol: ProtocolId::OmronFins,
                        bind,
                        options: BTreeMap::from([
                            ("memory_words".into(), DataValue::Unsigned(memory_words)),
                            (
                                "max_connections".into(),
                                DataValue::Unsigned(max_connections),
                            ),
                            (
                                "server_node".into(),
                                DataValue::Unsigned(u64::from(server_node)),
                            ),
                        ]),
                        devices,
                        points,
                    },
                })
                .await?
            {
                BackendResult::SimulatorStarted(info) => {
                    state.track_started_simulator(&info);
                    let _ = events.send(IndustrialEvent::SimulatorStarted(info)).await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid simulator result".to_string()),
            }
        }
        IndustrialCommand::StartMitsubishiMcSimulator {
            bind,
            memory_points,
            max_connections,
            devices,
            points,
        } => {
            if state.simulator_id.is_some() {
                return Err("Stop the active industrial simulator before starting another".into());
            }
            state.ensure_protocol(&ProtocolId::MitsubishiMc)?;
            match state
                .request(BackendCommand::StartConfiguredSimulator {
                    profile: SimulatorProfile {
                        protocol: ProtocolId::MitsubishiMc,
                        bind,
                        options: BTreeMap::from([
                            ("memory_points".into(), DataValue::Unsigned(memory_points)),
                            (
                                "max_connections".into(),
                                DataValue::Unsigned(max_connections),
                            ),
                        ]),
                        devices,
                        points,
                    },
                })
                .await?
            {
                BackendResult::SimulatorStarted(info) => {
                    state.track_started_simulator(&info);
                    let _ = events.send(IndustrialEvent::SimulatorStarted(info)).await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid simulator result".to_string()),
            }
        }
        IndustrialCommand::StopSimulator => state.stop_simulator(events).await,
        IndustrialCommand::ConnectModbus {
            serial,
            host,
            port,
            unit_id,
            timeout,
        } => {
            state.stop_points();
            if state.session_id.is_some() {
                return Err("Disconnect the active industrial session first".to_string());
            }
            let protocol = if serial.is_some() {
                ProtocolId::ModbusRtu
            } else {
                ProtocolId::ModbusTcp
            };
            state.ensure_protocol(&protocol)?;
            let mut endpoint = Endpoint::new(host, port);
            if let Some(serial) = serial {
                endpoint.options.extend(serial.options());
            }
            endpoint
                .options
                .insert("unit_id".to_string(), unit_id.to_string());
            let options = ConnectionOptions::new(endpoint, timeout);
            state.modbus_tcp_options = None;
            match state
                .request(BackendCommand::Connect {
                    protocol: protocol.clone(),
                    options: options.clone(),
                })
                .await?
            {
                BackendResult::Connected { session_id } => {
                    state.modbus_tcp_options = (protocol == ProtocolId::ModbusTcp).then_some(options);
                    state.session_id = Some(session_id);
                    state.session_protocol = Some(protocol.clone());
                    let _ = events
                        .send(IndustrialEvent::ConnectionChanged {
                            protocol: protocol.clone(),
                            connected: true,
                        })
                        .await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid connection result".to_string()),
            }
        }
        IndustrialCommand::ConnectOpcUa {
            host,
            port,
            endpoint_path,
            security,
            username,
            password,
            timeout,
        } => {
            if state.session_id.is_some() {
                return Err("Disconnect the active industrial session first".to_string());
            }
            state.ensure_protocol(&ProtocolId::OpcUa)?;
            let mut endpoint = Endpoint::new(host, port);
            let generation = state.monitor_generation.checked_add(1)
                .ok_or("Monitoring generation space exhausted; restart the workspace")?;
            endpoint.options.extend(security);
            endpoint.options.insert("path".into(), endpoint_path);
            if !username.is_empty() {
                endpoint.options.insert("username".into(), username);
                endpoint.options.insert("password".into(), password);
            }
            state.recovery.reset();
            let options = ConnectionOptions::new(endpoint, timeout);
            match state
                .request(BackendCommand::Connect {
                    protocol: ProtocolId::OpcUa,
                    options: options.clone(),
                })
                .await?
            {
                BackendResult::Connected { session_id } => {
                    state.recovery.options = Some(options);
                    state.session_id = Some(session_id);
                    state.session_protocol = Some(ProtocolId::OpcUa);
                    state.monitor_generation = generation;
                    let _ = events
                        .send(IndustrialEvent::ConnectionChanged {
                            protocol: ProtocolId::OpcUa,
                            connected: true,
                        })
                        .await;
                    let _ = events
                        .send(IndustrialEvent::MonitorSession { generation })
                        .await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid connection result".to_string()),
            }
        }
        IndustrialCommand::ConnectEthernetIp {
            host,
            port,
            timeout,
        } => {
            if state.session_id.is_some() {
                return Err("Disconnect the active industrial session first".to_string());
            }
            state.ensure_protocol(&ProtocolId::EthernetIp)?;
            match state
                .request(BackendCommand::Connect {
                    protocol: ProtocolId::EthernetIp,
                    options: ConnectionOptions::new(Endpoint::new(host, port), timeout),
                })
                .await?
            {
                BackendResult::Connected { session_id } => {
                    state.session_id = Some(session_id);
                    state.session_protocol = Some(ProtocolId::EthernetIp);
                    let _ = events
                        .send(IndustrialEvent::ConnectionChanged {
                            protocol: ProtocolId::EthernetIp,
                            connected: true,
                        })
                        .await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid connection result".to_string()),
            }
        }
        IndustrialCommand::ConnectBacnetIp {
            host,
            port,
            local_interface,
            local_port,
            timeout,
        } => {
            if state.session_id.is_some() {
                return Err("Disconnect the active industrial session first".to_string());
            }
            state.ensure_protocol(&ProtocolId::BacnetIp)?;
            let mut options = ConnectionOptions::new(Endpoint::new(host, port), timeout);
            options.endpoint.options.insert("local_interface".into(), local_interface);
            options.endpoint.options.insert("local_port".into(), local_port.to_string());
            match state
                .request(BackendCommand::Connect {
                    protocol: ProtocolId::BacnetIp,
                    options,
                })
                .await?
            {
                BackendResult::Connected { session_id } => {
                    state.session_id = Some(session_id);
                    state.session_protocol = Some(ProtocolId::BacnetIp);
                    let _ = events
                        .send(IndustrialEvent::ConnectionChanged {
                            protocol: ProtocolId::BacnetIp,
                            connected: true,
                        })
                        .await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid connection result".to_string()),
            }
        }
        IndustrialCommand::ConnectSiemensS7 {
            host,
            port,
            rack,
            slot,
            connection_type,
            timeout,
        } => {
            if state.session_id.is_some() {
                return Err("Disconnect the active industrial session first".to_string());
            }
            state.ensure_protocol(&ProtocolId::SiemensS7)?;
            let mut endpoint = Endpoint::new(host, port);
            endpoint.options.insert("rack".into(), rack.to_string());
            endpoint.options.insert("slot".into(), slot.to_string());
            endpoint
                .options
                .insert("connection_type".into(), connection_type.to_string());
            match state
                .request(BackendCommand::Connect {
                    protocol: ProtocolId::SiemensS7,
                    options: ConnectionOptions::new(endpoint, timeout),
                })
                .await?
            {
                BackendResult::Connected { session_id } => {
                    state.session_id = Some(session_id);
                    state.session_protocol = Some(ProtocolId::SiemensS7);
                    let _ = events
                        .send(IndustrialEvent::ConnectionChanged {
                            protocol: ProtocolId::SiemensS7,
                            connected: true,
                        })
                        .await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid connection result".to_string()),
            }
        }
        IndustrialCommand::ConnectOmronFins {
            host,
            port,
            source_node,
            destination_node,
            unit,
            word_order,
            timeout,
        } => {
            if state.session_id.is_some() {
                return Err("Disconnect the active industrial session first".to_string());
            }
            state.ensure_protocol(&ProtocolId::OmronFins)?;
            let mut endpoint = Endpoint::new(host, port);
            endpoint
                .options
                .insert("source_node".into(), source_node.to_string());
            endpoint
                .options
                .insert("destination_node".into(), destination_node.to_string());
            endpoint.options.insert("unit".into(), unit.to_string());
            endpoint.options.insert("word_order".into(), word_order);
            match state
                .request(BackendCommand::Connect {
                    protocol: ProtocolId::OmronFins,
                    options: ConnectionOptions::new(endpoint, timeout),
                })
                .await?
            {
                BackendResult::Connected { session_id } => {
                    state.session_id = Some(session_id);
                    state.session_protocol = Some(ProtocolId::OmronFins);
                    let _ = events
                        .send(IndustrialEvent::ConnectionChanged {
                            protocol: ProtocolId::OmronFins,
                            connected: true,
                        })
                        .await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid connection result".to_string()),
            }
        }
        IndustrialCommand::ConnectMitsubishiMc {
            host,
            port,
            plc_profile,
            frame,
            network,
            station,
            module_io,
            multidrop,
            timeout,
        } => {
            if state.session_id.is_some() {
                return Err("Disconnect the active industrial session first".to_string());
            }
            state.ensure_protocol(&ProtocolId::MitsubishiMc)?;
            let mut endpoint = Endpoint::new(host, port);
            endpoint.options.insert("plc_profile".into(), plc_profile);
            endpoint.options.insert("frame".into(), frame);
            endpoint
                .options
                .insert("network".into(), network.to_string());
            endpoint
                .options
                .insert("station".into(), station.to_string());
            endpoint
                .options
                .insert("module_io".into(), module_io.to_string());
            endpoint
                .options
                .insert("multidrop".into(), multidrop.to_string());
            match state
                .request(BackendCommand::Connect {
                    protocol: ProtocolId::MitsubishiMc,
                    options: ConnectionOptions::new(endpoint, timeout),
                })
                .await?
            {
                BackendResult::Connected { session_id } => {
                    state.session_id = Some(session_id);
                    state.session_protocol = Some(ProtocolId::MitsubishiMc);
                    let _ = events
                        .send(IndustrialEvent::ConnectionChanged {
                            protocol: ProtocolId::MitsubishiMc,
                            connected: true,
                        })
                        .await;
                    Ok(())
                }
                _ => Err("rustman-iotd returned an invalid connection result".to_string()),
            }
        }
        IndustrialCommand::Disconnect => state.disconnect(events).await,
        IndustrialCommand::ReadModbus { target, quantity } => {
            execute_operation(
                state,
                events,
                format!("Read {quantity} value(s) from {target}"),
                OperationRequest {
                    operation: OperationKind::Read,
                    target,
                    quantity: Some(u32::from(quantity)),
                    value: None,
                    options: BTreeMap::new(),
                },
            )
            .await
        }
        IndustrialCommand::WriteModbus { target, values } => {
            let value = if target.starts_with("coil:") {
                if values.iter().any(|value| *value > 1) {
                    return Err("Modbus coil values must be 0 or 1".to_string());
                }
                DataValue::List(
                    values
                        .iter()
                        .map(|value| DataValue::Boolean(*value == 1))
                        .collect(),
                )
            } else {
                DataValue::List(
                    values
                        .iter()
                        .map(|value| DataValue::Unsigned(u64::from(*value)))
                        .collect(),
                )
            };
            execute_operation(
                state,
                events,
                format!("Write {} value(s) to {target}", values.len()),
                OperationRequest {
                    operation: OperationKind::Write,
                    target,
                    quantity: None,
                    value: Some(value),
                    options: BTreeMap::new(),
                },
            )
            .await
        }
        IndustrialCommand::BacnetWorkspace { run_id, command } => {
            let result = async {
                if state.session_protocol != Some(ProtocolId::BacnetIp) {
                    return Err("Connect to a BACnet/IP endpoint first".to_string());
                }
                let session_id = state.session_id.clone().ok_or("BACnet session unavailable")?;
                let response = state.request(BackendCommand::Execute { session_id, request: command.request()? }).await?;
                match response {
                    BackendResult::Operation(response) => rustman_iot_api::bacnet::BacnetReply::decode(&response.value),
                    _ => Err("Invalid BACnet workspace response".into()),
                }
            }.await;
            let _ = events.send(IndustrialEvent::BacnetWorkspace { run_id, result }).await;
            Ok(())
        }
        IndustrialCommand::InspectOpcUa { request } => {
            if state.session_protocol != Some(ProtocolId::OpcUa) {
                return Err("Connect to an OPC UA endpoint first".into());
            }
            let operation = request.operation.clone();
            let group = rustman_iot_api::monitor_group_name(&request)?;
            let definition = if operation == OperationKind::Subscribe {
                Some(rustman_iot_api::OpcUaMonitorGroup::from_request(&request)?)
            } else { None };
            execute_operation(state, events, format!("OPC UA {:?}", operation), request).await?;
            match operation {
                OperationKind::Subscribe => {
                    state.monitor_groups.insert(group);
                    if let Some(definition) = definition { state.recovery.policy.record(definition)?; }
                    state.recovery_status(events, "Monitoring intent updated; only acknowledged groups are eligible for recovery.").await;
                }
                OperationKind::Unsubscribe => {
                    state.monitor_groups.remove(&group);
                    let _ = events
                        .send(IndustrialEvent::MonitorStopped {
                            name: group,
                            generation: state.monitor_generation,
                        })
                        .await;
                }
                _ => {}
            }
            Ok(())
        }

        IndustrialCommand::WriteOpcUa {
            node_id,
            value,
            data_type,
        } => {
            execute_operation(
                state,
                events,
                format!("Write OPC UA node {node_id}"),
                OperationRequest {
                    operation: OperationKind::Write,
                    target: node_id,
                    quantity: None,
                    value: Some(value),
                    options: BTreeMap::from([("data_type".into(), DataValue::Text(data_type))]),
                },
            )
            .await
        }
        IndustrialCommand::ReadEthernetIp { tag } => {
            execute_operation(
                state,
                events,
                format!("Read EtherNet/IP tag {tag}"),
                OperationRequest {
                    operation: OperationKind::Read,
                    target: tag,
                    quantity: None,
                    value: None,
                    options: BTreeMap::new(),
                },
            )
            .await
        }
        IndustrialCommand::WriteEthernetIp {
            tag,
            value,
            data_type,
        } => {
            execute_operation(
                state,
                events,
                format!("Write EtherNet/IP tag {tag}"),
                OperationRequest {
                    operation: OperationKind::Write,
                    target: tag,
                    quantity: None,
                    value: Some(value),
                    options: BTreeMap::from([("data_type".into(), DataValue::Text(data_type))]),
                },
            )
            .await
        }
        IndustrialCommand::ReadBacnetIp { target } => {
            execute_operation(
                state,
                events,
                format!("Read BACnet property {target}"),
                OperationRequest {
                    operation: OperationKind::Read,
                    target,
                    quantity: None,
                    value: None,
                    options: BTreeMap::new(),
                },
            )
            .await
        }
        IndustrialCommand::WriteBacnetIp {
            target,
            value,
            data_type,
            priority,
        } => {
            execute_operation(
                state,
                events,
                format!("Write BACnet property {target}"),
                OperationRequest {
                    operation: OperationKind::Write,
                    target,
                    quantity: None,
                    value: Some(value),
                    options: BTreeMap::from([
                        ("data_type".into(), DataValue::Text(data_type)),
                        ("priority".into(), DataValue::Unsigned(u64::from(priority))),
                    ]),
                },
            )
            .await
        }
        IndustrialCommand::ReadSiemensS7 {
            target,
            quantity,
            data_type,
        } => {
            execute_operation(
                state,
                events,
                format!("Read {quantity} Siemens S7 value(s) from {target}"),
                OperationRequest {
                    operation: OperationKind::Read,
                    target,
                    quantity: Some(quantity),
                    value: None,
                    options: BTreeMap::from([("data_type".into(), DataValue::Text(data_type))]),
                },
            )
            .await
        }
        IndustrialCommand::WriteSiemensS7 {
            target,
            value,
            data_type,
        } => {
            execute_operation(
                state,
                events,
                format!("Write Siemens S7 value to {target}"),
                OperationRequest {
                    operation: OperationKind::Write,
                    target,
                    quantity: None,
                    value: Some(value),
                    options: BTreeMap::from([("data_type".into(), DataValue::Text(data_type))]),
                },
            )
            .await
        }
        IndustrialCommand::ReadOmronFins {
            target,
            quantity,
            data_type,
            word_order,
        } => {
            execute_operation(
                state,
                events,
                format!("Read {quantity} Omron FINS value(s) from {target}"),
                OperationRequest {
                    operation: OperationKind::Read,
                    target,
                    quantity: Some(quantity),
                    value: None,
                    options: BTreeMap::from([
                        ("data_type".into(), DataValue::Text(data_type)),
                        ("word_order".into(), DataValue::Text(word_order)),
                    ]),
                },
            )
            .await
        }
        IndustrialCommand::WriteOmronFins {
            target,
            value,
            data_type,
            word_order,
        } => {
            execute_operation(
                state,
                events,
                format!("Write Omron FINS value to {target}"),
                OperationRequest {
                    operation: OperationKind::Write,
                    target,
                    quantity: None,
                    value: Some(value),
                    options: BTreeMap::from([
                        ("data_type".into(), DataValue::Text(data_type)),
                        ("word_order".into(), DataValue::Text(word_order)),
                    ]),
                },
            )
            .await
        }
        IndustrialCommand::ReadMitsubishiMc {
            target,
            quantity,
            data_type,
        } => {
            execute_operation(
                state,
                events,
                format!("Read {quantity} Mitsubishi MC value(s) from {target}"),
                OperationRequest {
                    operation: OperationKind::Read,
                    target,
                    quantity: Some(quantity),
                    value: None,
                    options: BTreeMap::from([("data_type".into(), DataValue::Text(data_type))]),
                },
            )
            .await
        }
        IndustrialCommand::WriteMitsubishiMc {
            target,
            value,
            data_type,
        } => {
            execute_operation(
                state,
                events,
                format!("Write Mitsubishi MC value to {target}"),
                OperationRequest {
                    operation: OperationKind::Write,
                    target,
                    quantity: None,
                    value: Some(value),
                    options: BTreeMap::from([("data_type".into(), DataValue::Text(data_type))]),
                },
            )
            .await
        }
        IndustrialCommand::Shutdown => Ok(()),
    }
}

async fn execute_operation(
    state: &mut RuntimeState,
    events: &EventSender,
    description: String,
    request: OperationRequest,
) -> Result<(), String> {
    let session_id = state.session_id.clone().ok_or_else(|| {
        "Connect to an industrial endpoint before executing operations".to_string()
    })?;
    let _ = events
        .send(IndustrialEvent::OperationStarted {
            description: description.clone(),
        })
        .await;
    let result = state
        .client
        .as_mut()
        .ok_or("Industrial backend is not running")?
        .request(BackendCommand::Execute {
            session_id,
            request,
        })
        .await;
    let closed = matches!(
        &result,
        Err(rustman_iot_client::ClientError::Backend {
            kind: rustman_iot_api::BackendFailureKind::Connection | rustman_iot_api::BackendFailureKind::TransientConnection | rustman_iot_api::BackendFailureKind::Timeout,
            ..
        })
    );
    if closed {
        let _ = state.disconnect(events).await;
    }
    let result = result.map_err(|error| error.to_string());
    match result? {
        BackendResult::Operation(response) => {
            let _ = events
                .send(IndustrialEvent::OperationCompleted {
                    monitor_generation: (state.session_protocol == Some(ProtocolId::OpcUa))
                        .then_some(state.monitor_generation),
                    description,
                    value: response.value,
                    diagnostics: response.diagnostics,
                })
                .await;
            Ok(())
        }
        _ => Err("rustman-iotd returned an invalid operation result".to_string()),
    }
}

pub(super) fn resolve_backend_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RUSTMAN_IOTD_PATH").map(PathBuf::from) {
        if path.is_file() {
            return Some(path);
        }
    }
    backend_path_candidates()
        .into_iter()
        .find(|path| path.is_file())
}

fn backend_path_candidates() -> Vec<PathBuf> {
    let binary_name = if cfg!(windows) {
        "rustman-iotd.exe"
    } else {
        "rustman-iotd"
    };
    std::env::current_exe()
        .map(|executable| crate::gui::installation::helper_candidates(&executable, binary_name))
        .unwrap_or_default()
}

pub fn parse_register_values(input: &str) -> Result<Vec<u16>, String> {
    let values = input
        .split([',', ' ', '\n', '\t'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<u16>()
                .map_err(|_| format!("Invalid 16-bit register value: {value}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if values.is_empty() {
        return Err("Enter at least one register value".to_string());
    }
    Ok(values)
}

pub fn display_data_value(value: &DataValue) -> serde_json::Value {
    match value {
        DataValue::Boolean(value) => serde_json::Value::Bool(*value),
        DataValue::Unsigned(value) => serde_json::Value::Number((*value).into()),
        DataValue::Signed(value) => serde_json::Value::Number((*value).into()),
        DataValue::Float(value) => serde_json::Number::from_f64(*value)
            .map(serde_json::Value::Number)
            .unwrap_or_else(|| serde_json::Value::String(value.to_string())),
        DataValue::Text(value) => serde_json::Value::String(value.clone()),
        DataValue::Bytes(value) => serde_json::Value::Array(
            value
                .iter()
                .map(|value| serde_json::Value::Number((*value).into()))
                .collect(),
        ),
        DataValue::List(values) => {
            serde_json::Value::Array(values.iter().map(display_data_value).collect())
        }
        DataValue::Object(values) => serde_json::Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), display_data_value(value)))
                .collect(),
        ),
        DataValue::Null => serde_json::Value::Null,
    }
}
