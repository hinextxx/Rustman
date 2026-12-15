use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};

use plc_comm_slmp::SlmpPlcProfile;
use rustman_iot_api::{
    DataValue, OperationKind, ProtocolId, SimulatorDataPoint, SimulatorEvent, SimulatorEventKind,
};
use rustman_iot_simulator::{
    SimulatorDescriptor, SimulatorError, SimulatorEventLog, SimulatorHandle,
    DEFAULT_SIMULATOR_EVENT_CAPACITY,
};
use thiserror::Error;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::frame::{read_request_frame, write_response_frame, McRequestFrame};
use crate::target::{McDataType, McTarget};
use crate::value::{encode_bits, encode_words};
mod simulation;

const COMMAND_DEVICE_READ: u16 = 0x0401;
const COMMAND_DEVICE_WRITE: u16 = 0x1401;
const END_SUCCESS: u16 = 0;
const END_UNSUPPORTED_COMMAND: u16 = 0xC059;
const END_INVALID_FORMAT: u16 = 0xC05C;
const END_INVALID_LENGTH: u16 = 0xC061;
const END_DEVICE_RANGE: u16 = 0xC056;

const BIT_DEVICE_CODES: [u16; 18] = [
    0x0091, 0x009C, 0x009D, 0x0090, 0x0092, 0x0093, 0x0094, 0x00A0, 0x0098, 0x00C1, 0x00C0, 0x00C7,
    0x00C6, 0x00C4, 0x00C3, 0x00A1, 0x00A2, 0x00A3,
];
const WORD_DEVICE_CODES: [u16; 13] = [
    0x00A9, 0x00A8, 0x00B4, 0x00C2, 0x00C8, 0x00C5, 0x00B5, 0x00CC, 0x00AF, 0x00B0, 0x002C, 0x00AB,
    0x002E,
];

#[derive(Clone, Debug)]
pub struct MitsubishiMcSimulatorConfig {
    pub bind: SocketAddr,
    pub memory_points: usize,
    pub max_connections: usize,
    pub points: Vec<SimulatorDataPoint>,
}

impl Default for MitsubishiMcSimulatorConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:0".parse().expect("static socket address"),
            memory_points: 65_536,
            max_connections: 8,
            points: Vec::new(),
        }
    }
}

#[derive(Debug, Error)]
pub enum MitsubishiMcSimulatorStartError {
    #[error("Mitsubishi MC simulator memory size must be between 1 and 1048576 points")]
    InvalidMemory,
    #[error("Mitsubishi MC simulator max connections must be greater than zero")]
    EmptyConnectionLimit,
    #[error("failed to start Mitsubishi MC simulator: {0}")]
    Start(String),
    #[error("invalid Mitsubishi MC simulator profile: {0}")]
    Profile(String),
}

pub struct MitsubishiMcSimulator {
    address: SocketAddr,
    events: SimulatorEventLog,
    handle: SimulatorHandle,
    target: Arc<simulation::Target>,
}

impl MitsubishiMcSimulator {
    /// Starts a deterministic Binary 3E/4E TCP simulator for common MELSEC devices.
    ///
    /// # Errors
    ///
    /// Returns an error when configuration validation or listener binding fails.
    pub async fn start(
        config: MitsubishiMcSimulatorConfig,
    ) -> Result<Self, MitsubishiMcSimulatorStartError> {
        if config.memory_points == 0 || config.memory_points > 1_048_576 {
            return Err(MitsubishiMcSimulatorStartError::InvalidMemory);
        }
        if config.max_connections == 0 {
            return Err(MitsubishiMcSimulatorStartError::EmptyConnectionLimit);
        }
        let listener = TcpListener::bind(config.bind)
            .await
            .map_err(|error| MitsubishiMcSimulatorStartError::Start(error.to_string()))?;
        let address = listener
            .local_addr()
            .map_err(|error| MitsubishiMcSimulatorStartError::Start(error.to_string()))?;
        let descriptor = SimulatorDescriptor {
            id: format!("mitsubishi-mc-{address}"),
            protocol: ProtocolId::MitsubishiMc,
            address,
        };
        let memory = Arc::new(if config.points.is_empty() {
            McMemory::deterministic(config.memory_points)
        } else {
            McMemory::configured(config.memory_points, &config.points)?
        });
        let max_connections = config.max_connections;
        let target = Arc::new(simulation::Target { memory: memory.clone(), points: config.points });
        let events = SimulatorEventLog::new(DEFAULT_SIMULATOR_EVENT_CAPACITY);
        let runtime_events = events.clone();
        let handle =
            SimulatorHandle::spawn_cancellable(descriptor, move |cancellation| async move {
                serve(
                    listener,
                    memory,
                    max_connections,
                    runtime_events,
                    cancellation,
                )
                .await
                .map_err(|error| SimulatorError::Task(error.to_string()))
            });
        Ok(Self {
            address,
            events,
            handle,
            target,
        })
    }

    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn simulation_target(&self) -> Arc<dyn rustman_iot_simulator::simulation::SimulationTarget> {
        self.target.clone()
    }

    pub fn events_after(&self, after_sequence: u64, limit: usize) -> Vec<SimulatorEvent> {
        self.events.events_after(after_sequence, limit)
    }

    /// Stops the local MC server and waits for its listener task to finish.
    ///
    /// # Errors
    ///
    /// Returns an error when the simulator task panics or reports a runtime failure.
    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        self.handle.shutdown().await
    }
}

#[derive(Debug)]
struct McMemory {
    words: RwLock<HashMap<u16, Vec<u16>>>,
    bits: RwLock<HashMap<u16, Vec<bool>>>,
    memory_points: usize,
    read_only: std::collections::HashSet<(u16, usize)>,
}

impl McMemory {
    fn empty(memory_points: usize) -> Self {
        let words = WORD_DEVICE_CODES
            .into_iter()
            .map(|code| (code, vec![0; memory_points]))
            .collect();
        let bits = BIT_DEVICE_CODES
            .into_iter()
            .map(|code| (code, vec![false; memory_points]))
            .collect();
        Self {
            words: RwLock::new(words),
            bits: RwLock::new(bits),
            memory_points,
            read_only: std::collections::HashSet::new(),
        }
    }

    fn deterministic(memory_points: usize) -> Self {
        let memory = Self::empty(memory_points);
        memory.write_seed_words(0x00A8, 100, &[1_234]);
        memory.write_seed_words(0x00A8, 102, &[0x3344, 0x1122]);
        memory.write_seed_words(0x00A8, 104, &f32_words(21.5));
        memory.write_seed_words(0x00B4, 0x10, &[0xCAFE]);
        memory.write_seed_bits(0x0090, 0, &[true, false, true]);
        memory.write_seed_bits(0x009C, 0x10, &[true]);
        memory
    }

    fn configured(
        memory_points: usize,
        points: &[SimulatorDataPoint],
    ) -> Result<Self, MitsubishiMcSimulatorStartError> {
        let mut memory = Self::empty(memory_points);
        for point in points.iter().filter(|point| point.enabled) {
            memory.apply_profile_point(point)?;
            if point.access == rustman_iot_api::SimulatorPointAccess::ReadOnly {
                let (code, range) = simulation::footprint(point).map_err(MitsubishiMcSimulatorStartError::Profile)?;
                memory.read_only.extend(range.map(|address| (code, address)));
            }
        }
        Ok(memory)
    }

    fn apply_profile_point(
        &self,
        point: &SimulatorDataPoint,
    ) -> Result<(), MitsubishiMcSimulatorStartError> {
        let target = McTarget::parse(&point.target, SlmpPlcProfile::QnU, Some(&point.data_type))
            .map_err(|error| MitsubishiMcSimulatorStartError::Profile(error.to_string()))?;
        let code = target.device.code().as_u16();
        let address = usize::try_from(target.device.number()).map_err(|_| {
            MitsubishiMcSimulatorStartError::Profile(format!(
                "Mitsubishi MC point '{}' has an invalid address",
                point.name
            ))
        })?;
        if target.data_type == McDataType::Bool {
            let values = encode_bits(&point.value)
                .map_err(|error| MitsubishiMcSimulatorStartError::Profile(error.to_string()))?;
            let end = address.checked_add(values.len()).ok_or_else(|| {
                MitsubishiMcSimulatorStartError::Profile(format!(
                    "Mitsubishi MC point '{}' has an invalid range",
                    point.name
                ))
            })?;
            let mut guard = self.bits.write().map_err(|_| {
                MitsubishiMcSimulatorStartError::Profile(
                    "Mitsubishi MC bit memory lock failed".into(),
                )
            })?;
            let destination = guard
                .get_mut(&code)
                .and_then(|values| values.get_mut(address..end))
                .ok_or_else(|| {
                    MitsubishiMcSimulatorStartError::Profile(format!(
                        "Mitsubishi MC point '{}' is outside configured memory",
                        point.name
                    ))
                })?;
            destination.copy_from_slice(&values);
            return Ok(());
        }
        let values = encode_words(&point.value, target.data_type)
            .map_err(|error| MitsubishiMcSimulatorStartError::Profile(error.to_string()))?;
        let end = address.checked_add(values.len()).ok_or_else(|| {
            MitsubishiMcSimulatorStartError::Profile(format!(
                "Mitsubishi MC point '{}' has an invalid range",
                point.name
            ))
        })?;
        let mut guard = self.words.write().map_err(|_| {
            MitsubishiMcSimulatorStartError::Profile("Mitsubishi MC word memory lock failed".into())
        })?;
        let destination = guard
            .get_mut(&code)
            .and_then(|values| values.get_mut(address..end))
            .ok_or_else(|| {
                MitsubishiMcSimulatorStartError::Profile(format!(
                    "Mitsubishi MC point '{}' is outside configured memory",
                    point.name
                ))
            })?;
        destination.copy_from_slice(&values);
        Ok(())
    }

    fn read(&self, access: DeviceAccess) -> std::result::Result<Vec<u8>, u16> {
        let start = usize::try_from(access.address).map_err(|_| END_DEVICE_RANGE)?;
        let count = usize::from(access.count);
        let end = start.checked_add(count).ok_or(END_DEVICE_RANGE)?;
        if end > self.memory_points {
            return Err(END_DEVICE_RANGE);
        }
        if access.bit_unit {
            let guard = self.bits.read().map_err(|_| END_INVALID_FORMAT)?;
            let values = guard.get(&access.code).ok_or(END_INVALID_FORMAT)?;
            return Ok(pack_bits(&values[start..end]));
        }
        let guard = self.words.read().map_err(|_| END_INVALID_FORMAT)?;
        let values = guard.get(&access.code).ok_or(END_INVALID_FORMAT)?;
        Ok(values[start..end]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect())
    }

    fn write(&self, access: DeviceAccess, data: &[u8]) -> std::result::Result<(), u16> {
        let start = usize::try_from(access.address).map_err(|_| END_DEVICE_RANGE)?;
        let count = usize::from(access.count);
        let end = start.checked_add(count).ok_or(END_DEVICE_RANGE)?;
        if (start..end).any(|address| self.read_only.contains(&(access.code, address))) {
            return Err(END_DEVICE_RANGE);
        }
        if end > self.memory_points {
            return Err(END_DEVICE_RANGE);
        }
        if access.bit_unit {
            if data.len() != count.div_ceil(2) {
                return Err(END_INVALID_LENGTH);
            }
            let decoded = unpack_bits(data, count)?;
            let mut guard = self.bits.write().map_err(|_| END_INVALID_FORMAT)?;
            let values = guard.get_mut(&access.code).ok_or(END_INVALID_FORMAT)?;
            values[start..end].copy_from_slice(&decoded);
            return Ok(());
        }
        if data.len() != count * 2 {
            return Err(END_INVALID_LENGTH);
        }
        let mut guard = self.words.write().map_err(|_| END_INVALID_FORMAT)?;
        let values = guard.get_mut(&access.code).ok_or(END_INVALID_FORMAT)?;
        for (destination, bytes) in values[start..end].iter_mut().zip(data.chunks_exact(2)) {
            *destination = u16::from_le_bytes([bytes[0], bytes[1]]);
        }
        Ok(())
    }

    fn write_seed_words(&self, code: u16, address: usize, values: &[u16]) {
        if let Ok(mut guard) = self.words.write() {
            if let Some(destination) = guard
                .get_mut(&code)
                .and_then(|words| words.get_mut(address..address.saturating_add(values.len())))
            {
                destination.copy_from_slice(values);
            }
        }
    }

    fn write_seed_bits(&self, code: u16, address: usize, values: &[bool]) {
        if let Ok(mut guard) = self.bits.write() {
            if let Some(destination) = guard
                .get_mut(&code)
                .and_then(|bits| bits.get_mut(address..address.saturating_add(values.len())))
            {
                destination.copy_from_slice(values);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct DeviceAccess {
    code: u16,
    address: u32,
    count: u16,
    bit_unit: bool,
}

impl DeviceAccess {
    fn parse(request: &McRequestFrame) -> std::result::Result<(Self, &[u8]), u16> {
        let (spec_size, bit_unit) = match request.subcommand {
            0x0000 => (4, false),
            0x0001 => (4, true),
            0x0002 => (6, false),
            0x0003 => (6, true),
            _ => return Err(END_INVALID_FORMAT),
        };
        if request.payload.len() < spec_size + 2 {
            return Err(END_INVALID_LENGTH);
        }
        let (address, code) = if spec_size == 4 {
            (
                u32::from(request.payload[0])
                    | (u32::from(request.payload[1]) << 8)
                    | (u32::from(request.payload[2]) << 16),
                u16::from(request.payload[3]),
            )
        } else {
            (
                u32::from_le_bytes(request.payload[..4].try_into().expect("address size")),
                u16::from_le_bytes(request.payload[4..6].try_into().expect("device code size")),
            )
        };
        if (bit_unit && !BIT_DEVICE_CODES.contains(&code))
            || (!bit_unit && !WORD_DEVICE_CODES.contains(&code))
        {
            return Err(END_INVALID_FORMAT);
        }
        let count_offset = spec_size;
        let count = u16::from_le_bytes([
            request.payload[count_offset],
            request.payload[count_offset + 1],
        ]);
        if count == 0 {
            return Err(END_INVALID_LENGTH);
        }
        Ok((
            Self {
                code,
                address,
                count,
                bit_unit,
            },
            &request.payload[spec_size + 2..],
        ))
    }
}

async fn serve(
    listener: TcpListener,
    memory: Arc<McMemory>,
    max_connections: usize,
    events: SimulatorEventLog,
    cancellation: CancellationToken,
) -> io::Result<()> {
    let permits = Arc::new(Semaphore::new(max_connections));
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            () = cancellation.cancelled() => break,
            Some(result) = connections.join_next(), if !connections.is_empty() => {
                if let Err(error) = result {
                    tracing::debug!(%error, "Mitsubishi MC simulator connection task ended unexpectedly");
                }
            }
            accepted = listener.accept() => {
                let (stream, peer) = accepted?;
                let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
                    drop(stream);
                    continue;
                };
                let memory = Arc::clone(&memory);
                let events = events.clone();
                let connection_cancellation = cancellation.clone();
                connections.spawn(async move {
                    let _permit = permit;
                    let _ = serve_connection(stream, peer, memory, events, connection_cancellation).await;
                });
            }
        }
    }
    connections.abort_all();
    while connections.join_next().await.is_some() {}
    Ok(())
}

async fn serve_connection(
    stream: TcpStream,
    peer: SocketAddr,
    memory: Arc<McMemory>,
    events: SimulatorEventLog,
    cancellation: CancellationToken,
) -> io::Result<()> {
    let mut opened = SimulatorEvent::new(
        ProtocolId::MitsubishiMc,
        SimulatorEventKind::ConnectionOpened,
        format!("Accepted Mitsubishi MC connection from {peer}"),
    );
    opened.peer = Some(peer.to_string());
    events.record(opened);
    let result = serve_connection_inner(stream, peer, memory, &events, cancellation).await;
    let kind = if result.is_ok() {
        SimulatorEventKind::ConnectionClosed
    } else {
        SimulatorEventKind::Error
    };
    let mut closed = SimulatorEvent::new(
        ProtocolId::MitsubishiMc,
        kind,
        result.as_ref().map_or_else(
            |error| format!("Mitsubishi MC connection failed: {error}"),
            |()| format!("Closed Mitsubishi MC connection from {peer}"),
        ),
    );
    closed.peer = Some(peer.to_string());
    events.record(closed);
    result
}

async fn serve_connection_inner(
    mut stream: TcpStream,
    peer: SocketAddr,
    memory: Arc<McMemory>,
    events: &SimulatorEventLog,
    cancellation: CancellationToken,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    loop {
        let request = tokio::select! {
            () = cancellation.cancelled() => return Ok(()),
            frame = read_request_frame(&mut stream) => match frame {
                Ok(frame) => frame,
                Err(error) if matches!(error.kind(), io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset) => return Ok(()),
                Err(error) => return Err(error),
            },
        };
        let (operation, target, request_value) = mc_request_metadata(&request);
        record_mc_event(
            events,
            peer,
            SimulatorEventKind::Request,
            operation.clone(),
            target.clone(),
            format!(
                "{} Mitsubishi MC {}",
                operation
                    .as_ref()
                    .map_or("Execute", |operation| match operation {
                        OperationKind::Read => "Read",
                        OperationKind::Write => "Write",
                        _ => "Execute",
                    }),
                target.as_deref().unwrap_or("command")
            ),
            request_value,
            request.raw.clone(),
        );
        let (end_code, response) = handle_request(&memory, &request);
        let raw = write_response_frame(&mut stream, &request, end_code, &response).await?;
        record_mc_event(
            events,
            peer,
            if end_code == END_SUCCESS {
                SimulatorEventKind::Response
            } else {
                SimulatorEventKind::Error
            },
            operation,
            target,
            if end_code == END_SUCCESS {
                "Sent Mitsubishi MC response".into()
            } else {
                format!("Mitsubishi MC request failed with end code 0x{end_code:04X}")
            },
            (!response.is_empty()).then_some(DataValue::Bytes(response)),
            raw,
        );
    }
}

fn mc_request_metadata(
    request: &McRequestFrame,
) -> (Option<OperationKind>, Option<String>, Option<DataValue>) {
    let operation = match request.command {
        COMMAND_DEVICE_READ => Some(OperationKind::Read),
        COMMAND_DEVICE_WRITE => Some(OperationKind::Write),
        _ => None,
    };
    let Ok((access, write_data)) = DeviceAccess::parse(request) else {
        return (operation, None, None);
    };
    let unit = if access.bit_unit { "bit" } else { "word" };
    let target = format!(
        "device-0x{:02X}:{} x{} {unit}(s)",
        access.code, access.address, access.count
    );
    (
        operation,
        Some(target),
        (!write_data.is_empty()).then(|| DataValue::Bytes(write_data.to_vec())),
    )
}

#[allow(clippy::too_many_arguments)]
fn record_mc_event(
    events: &SimulatorEventLog,
    peer: SocketAddr,
    kind: SimulatorEventKind,
    operation: Option<OperationKind>,
    target: Option<String>,
    summary: String,
    value: Option<DataValue>,
    raw: Vec<u8>,
) {
    let mut event = SimulatorEvent::new(ProtocolId::MitsubishiMc, kind, summary);
    event.peer = Some(peer.to_string());
    event.operation = operation;
    event.target = target;
    event.value = value;
    event.raw = raw;
    events.record(event);
}

fn handle_request(memory: &McMemory, request: &McRequestFrame) -> (u16, Vec<u8>) {
    match request.command {
        COMMAND_DEVICE_READ | COMMAND_DEVICE_WRITE => {
            let (access, write_data) = match DeviceAccess::parse(request) {
                Ok(access) => access,
                Err(code) => return (code, Vec::new()),
            };
            if request.command == COMMAND_DEVICE_READ {
                if !write_data.is_empty() {
                    return (END_INVALID_LENGTH, Vec::new());
                }
                return match memory.read(access) {
                    Ok(data) => (END_SUCCESS, data),
                    Err(code) => (code, Vec::new()),
                };
            }
            match memory.write(access, write_data) {
                Ok(()) => (END_SUCCESS, Vec::new()),
                Err(code) => (code, Vec::new()),
            }
        }
        _ => (END_UNSUPPORTED_COMMAND, Vec::new()),
    }
}

fn pack_bits(values: &[bool]) -> Vec<u8> {
    values
        .chunks(2)
        .map(|values| {
            (if values[0] { 0x10 } else { 0 }) | u8::from(values.get(1).copied().unwrap_or(false))
        })
        .collect()
}

fn unpack_bits(bytes: &[u8], count: usize) -> std::result::Result<Vec<bool>, u16> {
    let mut values = Vec::with_capacity(count);
    for byte in bytes {
        let high = byte >> 4;
        let low = byte & 0x0F;
        if high > 1 || low > 1 {
            return Err(END_INVALID_FORMAT);
        }
        if values.len() < count {
            values.push(high == 1);
        }
        if values.len() < count {
            values.push(low == 1);
        }
    }
    Ok(values)
}

fn f32_words(value: f32) -> [u16; 2] {
    let bytes = value.to_le_bytes();
    [
        u16::from_le_bytes([bytes[0], bytes[1]]),
        u16::from_le_bytes([bytes[2], bytes[3]]),
    ]
}
