use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};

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

use crate::frame::{
    build_memory_response, parse_memory_request, read_tcp_frame, write_tcp_frame, MemoryRequest,
    TCP_COMMAND_FINS_FRAME, TCP_COMMAND_NODE_ADDRESS,
};
use crate::target::{FinsDataType, FinsMemoryArea, FinsTarget};
use crate::value::{encode_values, FinsWordOrder};
mod simulation;

#[derive(Clone, Debug)]
pub struct OmronFinsSimulatorConfig {
    pub bind: SocketAddr,
    pub memory_words: usize,
    pub max_connections: usize,
    pub server_node: u8,
    pub points: Vec<SimulatorDataPoint>,
}

impl Default for OmronFinsSimulatorConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:0".parse().expect("static socket address"),
            memory_words: 65_536,
            max_connections: 8,
            server_node: 1,
            points: Vec::new(),
        }
    }
}

#[derive(Debug, Error)]
pub enum OmronFinsSimulatorStartError {
    #[error("Omron FINS simulator memory size must be between 1 and 65536 words")]
    InvalidMemory,
    #[error("Omron FINS simulator max connections must be greater than zero")]
    EmptyConnectionLimit,
    #[error("Omron FINS simulator server node must be greater than zero")]
    InvalidServerNode,
    #[error("failed to start Omron FINS simulator: {0}")]
    Start(String),
    #[error("invalid Omron FINS simulator profile: {0}")]
    Profile(String),
}

pub struct OmronFinsSimulator {
    address: SocketAddr,
    events: SimulatorEventLog,
    handle: SimulatorHandle,
    target: Arc<simulation::Target>,
}

impl OmronFinsSimulator {
    /// Starts a deterministic FINS/TCP PLC simulator with common Omron memory areas.
    ///
    /// # Errors
    ///
    /// Returns an error when configuration validation or listener binding fails.
    pub async fn start(
        config: OmronFinsSimulatorConfig,
    ) -> Result<Self, OmronFinsSimulatorStartError> {
        if config.memory_words == 0 || config.memory_words > 65_536 {
            return Err(OmronFinsSimulatorStartError::InvalidMemory);
        }
        if config.max_connections == 0 {
            return Err(OmronFinsSimulatorStartError::EmptyConnectionLimit);
        }
        if config.server_node == 0 {
            return Err(OmronFinsSimulatorStartError::InvalidServerNode);
        }
        let listener = TcpListener::bind(config.bind)
            .await
            .map_err(|error| OmronFinsSimulatorStartError::Start(error.to_string()))?;
        let address = listener
            .local_addr()
            .map_err(|error| OmronFinsSimulatorStartError::Start(error.to_string()))?;
        let descriptor = SimulatorDescriptor {
            id: format!("omron-fins-{address}"),
            protocol: ProtocolId::OmronFins,
            address,
        };
        let memory = Arc::new(if config.points.is_empty() {
            FinsMemory::deterministic(config.memory_words)
        } else {
            FinsMemory::configured(config.memory_words, &config.points)?
        });
        let server_node = config.server_node;
        let target = Arc::new(simulation::Target { memory: memory.clone(), points: config.points });
        let max_connections = config.max_connections;
        let events = SimulatorEventLog::new(DEFAULT_SIMULATOR_EVENT_CAPACITY);
        let runtime_events = events.clone();
        let handle =
            SimulatorHandle::spawn_cancellable(descriptor, move |cancellation| async move {
                serve(
                    listener,
                    memory,
                    server_node,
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

    /// Stops the local FINS/TCP server and waits for its listener task to finish.
    ///
    /// # Errors
    ///
    /// Returns an error when the simulator task panics or reports a runtime failure.
    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        self.handle.shutdown().await
    }
}

#[derive(Debug)]
struct FinsMemory {
    words: RwLock<HashMap<FinsMemoryArea, Vec<u16>>>,
    memory_words: usize,
    read_only: std::collections::HashSet<(FinsMemoryArea, usize)>,
}

impl FinsMemory {
    fn empty(memory_words: usize) -> Self {
        let mut words = HashMap::new();
        for area in [
            FinsMemoryArea::CoreIo,
            FinsMemoryArea::Work,
            FinsMemoryArea::Holding,
            FinsMemoryArea::DataMemory,
            FinsMemoryArea::Auxiliary,
            FinsMemoryArea::Extended(0),
        ] {
            words.insert(area, vec![0; memory_words]);
        }
        Self {
            words: RwLock::new(words),
            memory_words,
            read_only: std::collections::HashSet::new(),
        }
    }

    fn deterministic(memory_words: usize) -> Self {
        let memory = Self::empty(memory_words);
        memory.write_words(FinsMemoryArea::DataMemory, 100, &[1_234]);
        memory.write_words(FinsMemoryArea::DataMemory, 102, &[0xFC7C, 0xFFFF]);
        memory.write_words(FinsMemoryArea::DataMemory, 104, &[0x0000, 0x41AC]);
        memory.write_words(FinsMemoryArea::DataMemory, 106, &[0x0064, 0x0000]);
        memory.write_words(FinsMemoryArea::CoreIo, 0, &[0b0000_0000_0000_0010]);
        memory.write_words(FinsMemoryArea::Work, 10, &[0b0000_0000_0000_1000]);
        memory.write_words(FinsMemoryArea::Holding, 20, &[1]);
        memory.write_words(FinsMemoryArea::Auxiliary, 0, &[7]);
        memory.write_words(FinsMemoryArea::Extended(0), 100, &[0x1234]);
        memory
    }

    fn configured(
        memory_words: usize,
        points: &[SimulatorDataPoint],
    ) -> Result<Self, OmronFinsSimulatorStartError> {
        let mut memory = Self::empty(memory_words);
        for point in points.iter().filter(|point| point.enabled) {
            memory.apply_profile_point(point)?;
            if point.access == rustman_iot_api::SimulatorPointAccess::ReadOnly {
                let (area, bits) = simulation::footprint(point).map_err(OmronFinsSimulatorStartError::Profile)?;
                memory.read_only.extend(bits.map(|bit| (area, bit)));
            }
        }
        Ok(memory)
    }

    fn apply_profile_point(
        &self,
        point: &SimulatorDataPoint,
    ) -> Result<(), OmronFinsSimulatorStartError> {
        let target = FinsTarget::parse(&point.target)
            .and_then(|target| target.with_data_type(Some(&point.data_type)))
            .map_err(|error| OmronFinsSimulatorStartError::Profile(error.to_string()))?;
        let mut guard = self.words.write().map_err(|_| {
            OmronFinsSimulatorStartError::Profile("Omron FINS memory lock failed".into())
        })?;
        let words = guard
            .entry(target.area)
            .or_insert_with(|| vec![0; self.memory_words]);
        let start = usize::from(target.word_address);
        if target.data_type == FinsDataType::Bool {
            let DataValue::Boolean(value) = point.value else {
                return Err(OmronFinsSimulatorStartError::Profile(format!(
                    "Omron FINS point '{}' requires a boolean value",
                    point.name
                )));
            };
            let word = words.get_mut(start).ok_or_else(|| {
                OmronFinsSimulatorStartError::Profile(format!(
                    "Omron FINS point '{}' is outside configured memory",
                    point.name
                ))
            })?;
            let bit = target.bit_offset.unwrap_or_default();
            let mask = 1_u16 << bit;
            if value {
                *word |= mask;
            } else {
                *word &= !mask;
            }
            return Ok(());
        }
        let word_order = point
            .options
            .get("word_order")
            .and_then(|value| match value {
                DataValue::Text(value) => Some(value.as_str()),
                _ => None,
            })
            .map_or(Ok(FinsWordOrder::Abcd), FinsWordOrder::parse)
            .map_err(|error| OmronFinsSimulatorStartError::Profile(error.to_string()))?;
        let bytes = encode_values(point.value.clone(), target.data_type, word_order)
            .map_err(|error| OmronFinsSimulatorStartError::Profile(error.to_string()))?;
        let values = bytes
            .chunks_exact(2)
            .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
            .collect::<Vec<_>>();
        let end = start.checked_add(values.len()).ok_or_else(|| {
            OmronFinsSimulatorStartError::Profile(format!(
                "Omron FINS point '{}' has an invalid range",
                point.name
            ))
        })?;
        let destination = words.get_mut(start..end).ok_or_else(|| {
            OmronFinsSimulatorStartError::Profile(format!(
                "Omron FINS point '{}' is outside configured memory",
                point.name
            ))
        })?;
        destination.copy_from_slice(&values);
        Ok(())
    }

    fn read(&self, request: &MemoryRequest) -> std::result::Result<Vec<u8>, [u8; 2]> {
        let Some((area, bit_access)) = FinsMemoryArea::from_code(request.memory_code) else {
            return Err([0x11, 0x01]);
        };
        let mut guard = self.words.write().map_err(|_| [0x22, 0x01])?;
        let area_words = guard
            .entry(area)
            .or_insert_with(|| vec![0; self.memory_words]);
        if bit_access {
            let start = usize::from(request.word_address)
                .checked_mul(16)
                .and_then(|value| value.checked_add(usize::from(request.bit_offset)))
                .ok_or([0x11, 0x03])?;
            let end = start
                .checked_add(usize::from(request.count))
                .ok_or([0x11, 0x03])?;
            if request.bit_offset > 15 || end > area_words.len() * 16 {
                return Err([0x11, 0x03]);
            }
            return Ok((start..end)
                .map(|bit| u8::from(area_words[bit / 16] & (1 << (bit % 16)) != 0))
                .collect());
        }
        let start = usize::from(request.word_address);
        let end = start
            .checked_add(usize::from(request.count))
            .ok_or([0x11, 0x03])?;
        let values = area_words.get(start..end).ok_or([0x11, 0x03])?;
        Ok(values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect())
    }

    fn write(&self, request: &MemoryRequest) -> std::result::Result<(), [u8; 2]> {
        let Some((area, bit_access)) = FinsMemoryArea::from_code(request.memory_code) else {
            return Err([0x11, 0x01]);
        };
        let start = usize::from(request.word_address) * 16 + if bit_access { usize::from(request.bit_offset) } else { 0 };
        let count = usize::from(request.count) * if bit_access { 1 } else { 16 };
        if (start..start + count).any(|bit| self.read_only.contains(&(area, bit))) {
            return Err([0x21, 0x01]);
        }
        let mut guard = self.words.write().map_err(|_| [0x22, 0x01])?;
        let area_words = guard
            .entry(area)
            .or_insert_with(|| vec![0; self.memory_words]);
        if bit_access {
            if request.data.len() != usize::from(request.count) || request.bit_offset > 15 {
                return Err([0x11, 0x04]);
            }
            let start = usize::from(request.word_address)
                .checked_mul(16)
                .and_then(|value| value.checked_add(usize::from(request.bit_offset)))
                .ok_or([0x11, 0x03])?;
            let end = start.checked_add(request.data.len()).ok_or([0x11, 0x03])?;
            if end > area_words.len() * 16 {
                return Err([0x11, 0x03]);
            }
            for (offset, value) in request.data.iter().copied().enumerate() {
                if value > 1 {
                    return Err([0x11, 0x04]);
                }
                let bit = start + offset;
                let mask = 1_u16 << (bit % 16);
                if value == 0 {
                    area_words[bit / 16] &= !mask;
                } else {
                    area_words[bit / 16] |= mask;
                }
            }
            return Ok(());
        }
        let expected_bytes = usize::from(request.count)
            .checked_mul(2)
            .ok_or([0x11, 0x04])?;
        if request.data.len() != expected_bytes {
            return Err([0x11, 0x04]);
        }
        let start = usize::from(request.word_address);
        let end = start
            .checked_add(usize::from(request.count))
            .ok_or([0x11, 0x03])?;
        let destination = area_words.get_mut(start..end).ok_or([0x11, 0x03])?;
        for (word, bytes) in destination.iter_mut().zip(request.data.chunks_exact(2)) {
            *word = u16::from_be_bytes([bytes[0], bytes[1]]);
        }
        Ok(())
    }

    fn write_words(&self, area: FinsMemoryArea, address: usize, values: &[u16]) {
        if let Ok(mut guard) = self.words.write() {
            if let Some(destination) = guard
                .get_mut(&area)
                .and_then(|words| words.get_mut(address..address.saturating_add(values.len())))
            {
                destination.copy_from_slice(values);
            }
        }
    }
}

async fn serve(
    listener: TcpListener,
    memory: Arc<FinsMemory>,
    server_node: u8,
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
                    tracing::debug!(%error, "Omron FINS simulator connection task ended unexpectedly");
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
                    let _ = serve_connection(
                        stream,
                        peer,
                        memory,
                        server_node,
                        events,
                        connection_cancellation,
                    )
                    .await;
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
    memory: Arc<FinsMemory>,
    server_node: u8,
    events: SimulatorEventLog,
    cancellation: CancellationToken,
) -> io::Result<()> {
    let mut opened = SimulatorEvent::new(
        ProtocolId::OmronFins,
        SimulatorEventKind::ConnectionOpened,
        format!("Accepted Omron FINS connection from {peer}"),
    );
    opened.peer = Some(peer.to_string());
    events.record(opened);
    let result =
        serve_connection_inner(stream, peer, memory, server_node, &events, cancellation).await;
    let kind = if result.is_ok() {
        SimulatorEventKind::ConnectionClosed
    } else {
        SimulatorEventKind::Error
    };
    let mut closed = SimulatorEvent::new(
        ProtocolId::OmronFins,
        kind,
        result.as_ref().map_or_else(
            |error| format!("Omron FINS connection failed: {error}"),
            |()| format!("Closed Omron FINS connection from {peer}"),
        ),
    );
    closed.peer = Some(peer.to_string());
    events.record(closed);
    result
}

async fn serve_connection_inner(
    mut stream: TcpStream,
    peer: SocketAddr,
    memory: Arc<FinsMemory>,
    server_node: u8,
    events: &SimulatorEventLog,
    cancellation: CancellationToken,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let handshake = tokio::select! {
        () = cancellation.cancelled() => return Ok(()),
        frame = read_tcp_frame(&mut stream) => frame?,
    };
    if handshake.command != TCP_COMMAND_NODE_ADDRESS || handshake.payload.len() < 4 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Omron FINS simulator expected node negotiation",
        ));
    }
    let requested_node = u32::from_be_bytes(handshake.payload[..4].try_into().expect("node size"));
    let client_node = if requested_node == 0 {
        11
    } else {
        requested_node
    };
    if client_node > u32::from(u8::MAX) {
        write_tcp_frame(&mut stream, TCP_COMMAND_NODE_ADDRESS, 0x0000_0021, &[]).await?;
        return Ok(());
    }
    let mut nodes = Vec::with_capacity(8);
    nodes.extend_from_slice(&client_node.to_be_bytes());
    nodes.extend_from_slice(&u32::from(server_node).to_be_bytes());
    let response = write_tcp_frame(&mut stream, TCP_COMMAND_NODE_ADDRESS, 0, &nodes).await?;
    record_fins_frame(
        events,
        peer,
        SimulatorEventKind::Response,
        Some(OperationKind::Discover),
        Some("node-address".into()),
        "Negotiated Omron FINS node addresses".into(),
        None,
        response,
    );

    loop {
        let frame = tokio::select! {
            () = cancellation.cancelled() => return Ok(()),
            frame = read_tcp_frame(&mut stream) => match frame {
                Ok(frame) => frame,
                Err(error) if matches!(error.kind(), io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset) => return Ok(()),
                Err(error) => return Err(error),
            },
        };
        handle_fins_frame(&mut stream, peer, &memory, events, frame).await?;
    }
}

async fn handle_fins_frame(
    stream: &mut TcpStream,
    peer: SocketAddr,
    memory: &FinsMemory,
    events: &SimulatorEventLog,
    frame: crate::frame::TcpFrame,
) -> io::Result<()> {
    if frame.command != TCP_COMMAND_FINS_FRAME {
        write_tcp_frame(stream, frame.command, 0x0000_0003, &[]).await?;
        return Ok(());
    }
    let Ok(request) = parse_memory_request(&frame.payload) else {
        write_tcp_frame(stream, TCP_COMMAND_FINS_FRAME, 0x0000_0003, &[]).await?;
        return Ok(());
    };
    let operation = if request.command == [0x01, 0x01] {
        OperationKind::Read
    } else {
        OperationKind::Write
    };
    let target = format!(
        "area-0x{:02X}:{}.{} x{}",
        request.memory_code, request.word_address, request.bit_offset, request.count
    );
    record_fins_frame(
        events,
        peer,
        SimulatorEventKind::Request,
        Some(operation.clone()),
        Some(target.clone()),
        format!("{operation:?} Omron FINS memory at {target}"),
        (!request.data.is_empty()).then(|| DataValue::Bytes(request.data.clone())),
        frame.raw,
    );
    let (end_code, response_data) = if request.command == [0x01, 0x01] {
        match memory.read(&request) {
            Ok(data) => ([0, 0], data),
            Err(code) => (code, Vec::new()),
        }
    } else {
        match memory.write(&request) {
            Ok(()) => ([0, 0], Vec::new()),
            Err(code) => (code, Vec::new()),
        }
    };
    let response = build_memory_response(&request, end_code[0], end_code[1], &response_data);
    let raw = write_tcp_frame(stream, TCP_COMMAND_FINS_FRAME, 0, &response).await?;
    record_fins_frame(
        events,
        peer,
        if end_code == [0, 0] {
            SimulatorEventKind::Response
        } else {
            SimulatorEventKind::Error
        },
        Some(operation),
        Some(target),
        if end_code == [0, 0] {
            "Sent Omron FINS memory response".into()
        } else {
            format!(
                "Omron FINS request failed with {:02X}{:02X}",
                end_code[0], end_code[1]
            )
        },
        (!response_data.is_empty()).then_some(DataValue::Bytes(response_data)),
        raw,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn record_fins_frame(
    events: &SimulatorEventLog,
    peer: SocketAddr,
    kind: SimulatorEventKind,
    operation: Option<OperationKind>,
    target: Option<String>,
    summary: String,
    value: Option<DataValue>,
    raw: Vec<u8>,
) {
    let mut event = SimulatorEvent::new(ProtocolId::OmronFins, kind, summary);
    event.peer = Some(peer.to_string());
    event.operation = operation;
    event.target = target;
    event.value = value;
    event.raw = raw;
    events.record(event);
}
