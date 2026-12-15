use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;

use rustman_iot_api::{
    DataValue, OperationKind, ProtocolId, SimulatorDataPoint, SimulatorDevice, SimulatorEvent,
    SimulatorEventKind, SimulatorPointAccess,
};
use rustman_iot_simulator::{
    FaultAction, FaultController, FaultProfile, SimulatorDescriptor, SimulatorError,
    SimulatorEventLog, SimulatorHandle, DEFAULT_SIMULATOR_EVENT_CAPACITY,
};
use thiserror::Error;
use tokio::net::TcpListener;
use tokio_modbus::server::tcp::Server;
use tokio_modbus::server::Service;
use tokio_modbus::{ExceptionCode, Request, Response, SlaveRequest};

use crate::memory::{MemoryError, ModbusMemory, ModbusScenario};
mod access;
use access::WritePolicy;

#[derive(Clone, Debug)]
pub struct ModbusSimulatorConfig {
    pub bind: SocketAddr,
    pub memory_size: usize,
    pub scenario: ModbusScenario,
    pub devices: Vec<SimulatorDevice>,
    pub points: Vec<SimulatorDataPoint>,
    pub fault_profile: FaultProfile,
}

impl Default for ModbusSimulatorConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:0".parse().expect("valid default bind address"),
            memory_size: 65_536,
            scenario: ModbusScenario::default(),
            devices: Vec::new(),
            points: Vec::new(),
            fault_profile: FaultProfile::default(),
        }
    }
}

pub struct ModbusSimulator {
    memories: Arc<HashMap<u8, ModbusMemory>>,
    events: SimulatorEventLog,
    handle: SimulatorHandle,
}

#[derive(Debug, Error)]
pub enum ModbusSimulatorStartError {
    #[error("failed to bind Modbus simulator: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid Modbus simulator scenario: {0}")]
    Memory(#[from] MemoryError),
    #[error("invalid Modbus simulator profile: {0}")]
    Profile(String),
}

impl ModbusSimulator {
    /// Binds the TCP listener and starts a deterministic Modbus simulator.
    ///
    /// # Errors
    ///
    /// Returns an error when the listener cannot be bound or a scenario address is invalid.
    pub async fn start(config: ModbusSimulatorConfig) -> Result<Self, ModbusSimulatorStartError> {
        let memories = Arc::new(build_memories(&config).await?);
        let write_policy = Arc::new(WritePolicy::new(&config)?);
        let listener = TcpListener::bind(config.bind).await?;
        let address = listener.local_addr()?;
        let events = SimulatorEventLog::new(DEFAULT_SIMULATOR_EVENT_CAPACITY);
        let service = ModbusService {
            memories: Arc::clone(&memories),
            write_policy,
            faults: FaultController::new(config.fault_profile),
            events: events.clone(),
            peer: None,
            protocol: ProtocolId::ModbusTcp,
        };
        let descriptor = SimulatorDescriptor {
            id: format!("modbus-tcp-{address}"),
            protocol: ProtocolId::ModbusTcp,
            address,
        };
        let handle =
            SimulatorHandle::spawn_cancellable(descriptor, move |cancellation| async move {
                let server = Server::new(listener);
                let on_connected = move |stream, socket_addr: SocketAddr| {
                    let mut event = SimulatorEvent::new(
                        ProtocolId::ModbusTcp,
                        SimulatorEventKind::ConnectionOpened,
                        format!("Accepted Modbus TCP connection from {socket_addr}"),
                    );
                    event.peer = Some(socket_addr.to_string());
                    service.events.record(event);
                    let service = service.for_peer(socket_addr);
                    async move {
                        tracing::debug!(%socket_addr, "accepted Modbus TCP connection");
                        Ok(Some((service, stream)))
                    }
                };
                server
                    .serve_until(
                        &on_connected,
                        |error| tracing::warn!(%error, "Modbus TCP connection failed"),
                        cancellation.cancelled_owned(),
                    )
                    .await
                    .map_err(|error| SimulatorError::Task(error.to_string()))?;
                Ok(())
            });

        Ok(Self {
            memories,
            events,
            handle,
        })
    }

    /// Returns the actual bound address, including an OS-assigned port when configured with zero.
    pub fn address(&self) -> SocketAddr {
        self.handle.descriptor().address
    }

    /// Returns the memory model used by the running simulator.
    pub fn memory(&self, unit_id: u8) -> Option<&ModbusMemory> {
        self.memories.get(&unit_id)
    }

    /// Retains the service-local model; never connects through a remote client.
    /// # Errors
    /// Rejects invalid unit mappings.
    pub fn simulation_target(&self, devices: &[SimulatorDevice]) -> Result<Arc<dyn rustman_iot_simulator::simulation::SimulationTarget>, String> {
        crate::simulation::target(Arc::clone(&self.memories), devices)
    }

    pub fn events_after(&self, after_sequence: u64, limit: usize) -> Vec<SimulatorEvent> {
        self.events.events_after(after_sequence, limit)
    }

    /// Requests simulator shutdown and waits for the server task.
    ///
    /// # Errors
    ///
    /// Returns an error when the server task panics or reports a runtime failure.
    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        self.handle.shutdown().await
    }
}

#[derive(Clone)]
pub(crate) struct ModbusService {
    protocol: ProtocolId,
    memories: Arc<HashMap<u8, ModbusMemory>>,
    write_policy: Arc<WritePolicy>,
    faults: FaultController,
    events: SimulatorEventLog,
    peer: Option<SocketAddr>,
}

impl ModbusService {
    pub(crate) async fn rtu(
        config: &ModbusSimulatorConfig,
    ) -> Result<Self, ModbusSimulatorStartError> {
        if !(1..=65_536).contains(&config.memory_size) || config.devices.len() > 247 {
            return Err(ModbusSimulatorStartError::Profile(
                "RTU memory size must be 1-65536 with at most 247 devices".into(),
            ));
        }
        let memories = build_memories(config).await?;
        if memories.keys().any(|unit| !(1..=247).contains(unit)) {
            return Err(ModbusSimulatorStartError::Profile(
                "RTU units must be between 1 and 247".into(),
            ));
        }
        Ok(Self {
            memories: Arc::new(memories),
            write_policy: Arc::new(WritePolicy::new(config)?),
            faults: FaultController::new(config.fault_profile.clone()),
            events: SimulatorEventLog::new(DEFAULT_SIMULATOR_EVENT_CAPACITY),
            peer: None,
            protocol: ProtocolId::ModbusRtu,
        })
    }

    pub(crate) fn events(&self) -> SimulatorEventLog {
        self.events.clone()
    }
    pub(crate) fn memories(&self) -> Arc<HashMap<u8, ModbusMemory>> { Arc::clone(&self.memories) }
    pub(crate) fn has_unit(&self, unit: u8) -> bool {
        self.memories.contains_key(&unit)
    }

    fn for_peer(&self, peer: SocketAddr) -> Self {
        Self {
            memories: Arc::clone(&self.memories),
            write_policy: Arc::clone(&self.write_policy),
            faults: self.faults.clone(),
            events: self.events.clone(),
            peer: Some(peer),
            protocol: self.protocol.clone(),
        }
    }
}

impl Service for ModbusService {
    type Request = SlaveRequest<'static>;
    type Response = Response;
    type Exception = ExceptionCode;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Exception>> + Send>>;

    fn call(&self, request: Self::Request) -> Self::Future {
        let memories = Arc::clone(&self.memories);
        let write_policy = Arc::clone(&self.write_policy);
        let action = self.faults.next_action();
        let events = self.events.clone();
        let peer = self.peer;
        let protocol = self.protocol.clone();
        Box::pin(async move {
            let (operation, target, value) = modbus_request_metadata(&request.request);
            let mut request_event = SimulatorEvent::new(
                protocol.clone(),
                SimulatorEventKind::Request,
                format!("Unit {} {operation:?} {target}", request.slave),
            );
            request_event.peer = peer.map(|peer| peer.to_string());
            request_event.operation = Some(operation.clone());
            request_event.target = Some(target.clone());
            request_event.value = value;
            events.record(request_event);
            match action {
                FaultAction::Continue => {}
                FaultAction::Delay(delay) => tokio::time::sleep(delay).await,
                FaultAction::Reject => {
                    record_modbus_error(
                        &events,
                        protocol.clone(),
                        peer,
                        operation,
                        target,
                        ExceptionCode::ServerDeviceFailure,
                    );
                    return Err(ExceptionCode::ServerDeviceFailure);
                }
            }
            let result = match memories.get(&request.slave) {
                Some(memory) => match write_policy.check(request.slave, &request.request) {
                    Ok(()) => process_request(memory, request.request).await,
                    Err(error) => Err(error),
                },
                None => Err(ExceptionCode::GatewayTargetDevice),
            };
            match &result {
                Ok(response) => {
                    let mut event = SimulatorEvent::new(
                        protocol.clone(),
                        SimulatorEventKind::Response,
                        format!("Unit {} completed {target}", request.slave),
                    );
                    event.peer = peer.map(|peer| peer.to_string());
                    event.operation = Some(operation);
                    event.target = Some(target);
                    event.value = modbus_response_value(response);
                    events.record(event);
                }
                Err(error) => {
                    record_modbus_error(&events, protocol, peer, operation, target, *error);
                }
            }
            result
        })
    }
}

fn modbus_request_metadata(request: &Request<'_>) -> (OperationKind, String, Option<DataValue>) {
    match request {
        Request::ReadCoils(address, quantity) => (
            OperationKind::Read,
            format!("coil:{address} x{quantity}"),
            None,
        ),
        Request::ReadDiscreteInputs(address, quantity) => (
            OperationKind::Read,
            format!("discrete:{address} x{quantity}"),
            None,
        ),
        Request::ReadInputRegisters(address, quantity) => (
            OperationKind::Read,
            format!("input:{address} x{quantity}"),
            None,
        ),
        Request::ReadHoldingRegisters(address, quantity) => (
            OperationKind::Read,
            format!("holding:{address} x{quantity}"),
            None,
        ),
        Request::WriteSingleCoil(address, value) => (
            OperationKind::Write,
            format!("coil:{address}"),
            Some(DataValue::Boolean(*value)),
        ),
        Request::WriteMultipleCoils(address, values) => (
            OperationKind::Write,
            format!("coil:{address} x{}", values.len()),
            Some(DataValue::List(
                values.iter().copied().map(DataValue::Boolean).collect(),
            )),
        ),
        Request::WriteSingleRegister(address, value) => (
            OperationKind::Write,
            format!("holding:{address}"),
            Some(DataValue::Unsigned(u64::from(*value))),
        ),
        Request::WriteMultipleRegisters(address, values) => (
            OperationKind::Write,
            format!("holding:{address} x{}", values.len()),
            Some(DataValue::List(
                values
                    .iter()
                    .copied()
                    .map(u64::from)
                    .map(DataValue::Unsigned)
                    .collect(),
            )),
        ),
        _ => (OperationKind::Discover, "unsupported function".into(), None),
    }
}

fn modbus_response_value(response: &Response) -> Option<DataValue> {
    match response {
        Response::ReadCoils(values) | Response::ReadDiscreteInputs(values) => Some(
            DataValue::List(values.iter().copied().map(DataValue::Boolean).collect()),
        ),
        Response::ReadInputRegisters(values) | Response::ReadHoldingRegisters(values) => {
            Some(DataValue::List(
                values
                    .iter()
                    .copied()
                    .map(u64::from)
                    .map(DataValue::Unsigned)
                    .collect(),
            ))
        }
        Response::WriteSingleCoil(_, value) => Some(DataValue::Boolean(*value)),
        Response::WriteSingleRegister(_, value) => Some(DataValue::Unsigned(u64::from(*value))),
        Response::WriteMultipleCoils(_, count) | Response::WriteMultipleRegisters(_, count) => {
            Some(DataValue::Unsigned(u64::from(*count)))
        }
        _ => None,
    }
}

fn record_modbus_error(
    events: &SimulatorEventLog,
    protocol: ProtocolId,
    peer: Option<SocketAddr>,
    operation: OperationKind,
    target: String,
    error: ExceptionCode,
) {
    let mut event = SimulatorEvent::new(
        protocol,
        SimulatorEventKind::Error,
        format!("Modbus request failed with {error:?}"),
    );
    event.peer = peer.map(|peer| peer.to_string());
    event.operation = Some(operation);
    event.target = Some(target);
    events.record(event);
}

fn device_units(config: &ModbusSimulatorConfig) -> Result<HashMap<&str, u8>, ModbusSimulatorStartError> {
    let mut device_units = HashMap::new();
    for device in config.devices.iter().filter(|device| device.enabled) {
        let unit_id = device
            .options
            .get("unit_id")
            .map_or_else(
                || device.id.trim().parse::<u8>().ok(),
                |value| match value {
                    DataValue::Unsigned(value) => u8::try_from(*value).ok(),
                    _ => None,
                },
            )
            .ok_or_else(|| {
                ModbusSimulatorStartError::Profile(format!(
                    "Modbus device '{}' needs a unit_id from 1 to 255",
                    device.id
                ))
            })?;
        if unit_id == 0 {
            return Err(ModbusSimulatorStartError::Profile(
                "Modbus unit id 0 is reserved for broadcast requests".into(),
            ));
        }
        if device_units.insert(device.id.as_str(), unit_id).is_some() {
            return Err(ModbusSimulatorStartError::Profile(format!(
                "duplicate Modbus device id '{}'",
                device.id
            )));
        }
    }
    if device_units.is_empty() {
        device_units.insert("unit-1", 1);
    }

    if device_units.values().collect::<std::collections::HashSet<_>>().len() != device_units.len() {
        return Err(ModbusSimulatorStartError::Profile("Duplicate enabled Modbus unit IDs".into()));
    }
    Ok(device_units)
}

async fn build_memories(
    config: &ModbusSimulatorConfig,
) -> Result<HashMap<u8, ModbusMemory>, ModbusSimulatorStartError> {
    if !(1..=65536).contains(&config.memory_size) || config.devices.len() > 255 {
        return Err(ModbusSimulatorStartError::Profile(
            "Modbus memory size must be 1-65536 with at most 255 devices".into(),
        ));
    }
    let device_units = device_units(config)?;

    let mut scenarios = device_units
        .values()
        .copied()
        .map(|unit_id| (unit_id, ModbusScenario::default()))
        .collect::<HashMap<_, _>>();
    scenarios.entry(1).or_default().merge_from(&config.scenario);
    for point in config.points.iter().filter(|point| point.enabled) {
        let unit_id = if point.device_id.is_empty() {
            1
        } else {
            *device_units.get(point.device_id.as_str()).ok_or_else(|| {
                ModbusSimulatorStartError::Profile(format!(
                    "Modbus point '{}' references unknown device '{}'",
                    point.name, point.device_id
                ))
            })?
        };
        apply_point(
            scenarios.entry(unit_id).or_default(),
            point,
            config.memory_size,
        )?;
    }

    let mut memories = HashMap::new();
    for (unit_id, scenario) in scenarios {
        let memory = ModbusMemory::with_size(config.memory_size);
        memory.apply_scenario(&scenario).await?;
        memories.insert(unit_id, memory);
    }
    let points = config.points.iter().filter(|p| p.enabled).cloned().collect::<Vec<_>>();
    let target = crate::simulation::target(Arc::new(memories.clone()), &config.devices)
        .map_err(ModbusSimulatorStartError::Profile)?;
    target.validate(&points).map_err(ModbusSimulatorStartError::Profile)?;
    for point in &points {
        rustman_iot_application::simulation::Generator::new(&point.data_type, point.value.clone(), &point.simulation, 100)
            .map_err(ModbusSimulatorStartError::Profile)?;
    }
    Ok(memories)
}

fn apply_point(
    scenario: &mut ModbusScenario,
    point: &SimulatorDataPoint,
    memory_size: usize,
) -> Result<(), ModbusSimulatorStartError> {
    let (area, address) = parse_profile_target(&point.target)?;
    if usize::from(address) >= memory_size {
        return Err(ModbusSimulatorStartError::Profile(format!(
            "Modbus point '{}' is outside configured memory",
            point.name
        )));
    }
    match area {
        ProfileArea::Coil | ProfileArea::DiscreteInput => {
            let DataValue::Boolean(value) = point.value else {
                return Err(ModbusSimulatorStartError::Profile("Bit points require bool".into()));
            };
            if point.data_type != "bool" {
                return Err(ModbusSimulatorStartError::Profile("Bit points require bool type".into()));
            }
            if area == ProfileArea::Coil { scenario.coils.insert(address, value); }
            else { scenario.discrete_inputs.insert(address, value); }
        }
        ProfileArea::InputRegister | ProfileArea::HoldingRegister => {
            let words = crate::simulation::registers(point, &point.value).map_err(ModbusSimulatorStartError::Profile)?;
            if usize::from(address) + words.len() > memory_size || usize::from(address) + words.len() > 65536 {
                return Err(ModbusSimulatorStartError::Profile("Register span exceeds simulator memory".into()));
            }
            let destination = if area == ProfileArea::InputRegister { &mut scenario.input_registers } else { &mut scenario.holding_registers };
            for (offset, word) in words.into_iter().enumerate() {
                let index = u16::try_from(usize::from(address) + offset).map_err(|_| ModbusSimulatorStartError::Profile("Register address overflow".into()))?;
                destination.insert(index, word);
            }
        }
    }
    let should_be_read_only = matches!(
        area,
        ProfileArea::DiscreteInput | ProfileArea::InputRegister
    );
    if should_be_read_only && point.access != SimulatorPointAccess::ReadOnly {
        return Err(ModbusSimulatorStartError::Profile(format!(
            "Modbus point '{}' uses a read-only address space",
            point.name
        )));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ProfileArea {
    Coil,
    DiscreteInput,
    InputRegister,
    HoldingRegister,
}

pub(crate) fn parse_profile_target(target: &str) -> Result<(ProfileArea, u16), ModbusSimulatorStartError> {
    let (area, address) = target.split_once(':').ok_or_else(|| {
        ModbusSimulatorStartError::Profile(
            "Modbus targets use <area>:<address>, for example holding:100".into(),
        )
    })?;
    let area = match area.trim().to_ascii_lowercase().as_str() {
        "coil" | "coils" => ProfileArea::Coil,
        "discrete" | "discrete-input" | "discrete_inputs" => ProfileArea::DiscreteInput,
        "input" | "input-register" | "input_registers" => ProfileArea::InputRegister,
        "holding" | "holding-register" | "holding_registers" => ProfileArea::HoldingRegister,
        _ => {
            return Err(ModbusSimulatorStartError::Profile(format!(
                "unknown Modbus address space '{area}'"
            )))
        }
    };
    let address = address.trim().parse::<u16>().map_err(|_| {
        ModbusSimulatorStartError::Profile(format!("invalid Modbus address in target '{target}'"))
    })?;
    Ok((area, address))
}

trait MergeScenario {
    fn merge_from(&mut self, other: &Self);
}

impl MergeScenario for ModbusScenario {
    fn merge_from(&mut self, other: &Self) {
        self.coils.extend(other.coils.clone());
        self.discrete_inputs.extend(other.discrete_inputs.clone());
        self.input_registers.extend(other.input_registers.clone());
        self.holding_registers
            .extend(other.holding_registers.clone());
    }
}

async fn process_request(
    memory: &ModbusMemory,
    request: Request<'static>,
) -> Result<Response, ExceptionCode> {
    match request {
        Request::ReadCoils(address, quantity) => memory
            .read_coils(address, quantity)
            .await
            .map(Response::ReadCoils)
            .map_err(memory_exception),
        Request::ReadDiscreteInputs(address, quantity) => memory
            .read_discrete_inputs(address, quantity)
            .await
            .map(Response::ReadDiscreteInputs)
            .map_err(memory_exception),
        Request::ReadInputRegisters(address, quantity) => memory
            .read_input_registers(address, quantity)
            .await
            .map(Response::ReadInputRegisters)
            .map_err(memory_exception),
        Request::ReadHoldingRegisters(address, quantity) => memory
            .read_holding_registers(address, quantity)
            .await
            .map(Response::ReadHoldingRegisters)
            .map_err(memory_exception),
        Request::WriteSingleCoil(address, value) => {
            memory
                .write_coils(address, &[value])
                .await
                .map_err(memory_exception)?;
            Ok(Response::WriteSingleCoil(address, value))
        }
        Request::WriteMultipleCoils(address, values) => {
            memory
                .write_coils(address, values.as_ref())
                .await
                .map_err(memory_exception)?;
            Ok(Response::WriteMultipleCoils(
                address,
                u16::try_from(values.len()).map_err(|_| ExceptionCode::IllegalDataValue)?,
            ))
        }
        Request::WriteSingleRegister(address, value) => {
            memory
                .write_holding_registers(address, &[value])
                .await
                .map_err(memory_exception)?;
            Ok(Response::WriteSingleRegister(address, value))
        }
        Request::WriteMultipleRegisters(address, values) => {
            memory
                .write_holding_registers(address, values.as_ref())
                .await
                .map_err(memory_exception)?;
            Ok(Response::WriteMultipleRegisters(
                address,
                u16::try_from(values.len()).map_err(|_| ExceptionCode::IllegalDataValue)?,
            ))
        }
        _ => Err(ExceptionCode::IllegalFunction),
    }
}

fn memory_exception(_error: MemoryError) -> ExceptionCode {
    ExceptionCode::IllegalDataAddress
}
