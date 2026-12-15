use std::net::SocketAddr;

use rustman_iot_api::{
    DataValue, OperationKind, ProtocolId, SimulatorDataPoint, SimulatorEvent, SimulatorEventKind,
};
use rustman_iot_simulator::{
    SimulatorDescriptor, SimulatorError, SimulatorEventLog, SimulatorHandle,
    DEFAULT_SIMULATOR_EVENT_CAPACITY,
};
use thiserror::Error;

use crate::server::{area, CpuState, DataStore, S7Server, ServerConfig};
use crate::target::{S7DataType, S7Target};

#[derive(Clone, Debug)]
pub struct SiemensS7SimulatorConfig {
    pub bind: SocketAddr,
    pub memory_size: usize,
    pub max_connections: usize,
    pub points: Vec<SimulatorDataPoint>,
}

impl Default for SiemensS7SimulatorConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:0".parse().expect("static socket address"),
            memory_size: 65_536,
            max_connections: 8,
            points: Vec::new(),
        }
    }
}

#[derive(Debug, Error)]
pub enum SiemensS7SimulatorStartError {
    #[error("Siemens S7 simulator memory size must be greater than zero")]
    EmptyMemory,
    #[error("Siemens S7 simulator max connections must be greater than zero")]
    EmptyConnectionLimit,
    #[error("failed to start Siemens S7 simulator: {0}")]
    Start(String),
    #[error("invalid Siemens S7 simulator profile: {0}")]
    Profile(String),
}

pub struct SiemensS7Simulator {
    address: SocketAddr,
    events: SimulatorEventLog,
    handle: SimulatorHandle,
}

impl SiemensS7Simulator {
    /// Starts a deterministic `S7Comm` PLC simulator with DB, marker, input, and output areas.
    ///
    /// # Errors
    ///
    /// Returns an error when the configuration is invalid or the TCP listener cannot bind.
    pub async fn start(
        config: SiemensS7SimulatorConfig,
    ) -> Result<Self, SiemensS7SimulatorStartError> {
        if config.memory_size == 0 {
            return Err(SiemensS7SimulatorStartError::EmptyMemory);
        }
        if config.max_connections == 0 {
            return Err(SiemensS7SimulatorStartError::EmptyConnectionLimit);
        }

        let store = simulator_store(config.memory_size, &config.points)?;
        let events = SimulatorEventLog::new(DEFAULT_SIMULATOR_EVENT_CAPACITY);
        observe_store_access(&store, &events);
        let server = S7Server::bind(ServerConfig {
            bind_addr: config.bind,
            max_connections: config.max_connections,
        })
        .await
        .map_err(|error| SiemensS7SimulatorStartError::Start(error.to_string()))?;
        let address = server
            .local_addr()
            .map_err(|error| SiemensS7SimulatorStartError::Start(error.to_string()))?;
        let descriptor = SimulatorDescriptor {
            id: format!("siemens-s7-{address}"),
            protocol: ProtocolId::SiemensS7,
            address,
        };
        let handle =
            SimulatorHandle::spawn_cancellable(descriptor, move |cancellation| async move {
                tokio::select! {
                    () = cancellation.cancelled() => Ok(()),
                    result = server.serve(store) => result
                        .map_err(|error| SimulatorError::Task(error.to_string())),
                }
            });

        Ok(Self {
            address,
            events,
            handle,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn events_after(&self, after_sequence: u64, limit: usize) -> Vec<SimulatorEvent> {
        self.events.events_after(after_sequence, limit)
    }

    /// Stops the local `S7Comm` server and waits for its listener task to finish.
    ///
    /// # Errors
    ///
    /// Returns an error when the simulator task panics or reports a runtime failure.
    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        self.handle.shutdown().await
    }
}

fn observe_store_access(store: &DataStore, events: &SimulatorEventLog) {
    let read_events = events.clone();
    store.on_read(move |info| {
        read_events.record(s7_access_event(info, OperationKind::Read));
    });
    let write_events = events.clone();
    store.on_write(move |info| {
        write_events.record(s7_access_event(info, OperationKind::Write));
    });
}

fn s7_access_event(
    info: &crate::server::store::EventInfo,
    operation: OperationKind,
) -> SimulatorEvent {
    let target = match info.area {
        area::DATA_BLOCK => format!("DB{}.DBB{}", info.db_number, info.start),
        area::MARKERS => format!("MB{}", info.start),
        area::PROCESS_INPUTS => format!("IB{}", info.start),
        area::PROCESS_OUTPUTS => format!("QB{}", info.start),
        area_code => format!("area-0x{area_code:02X}:{}", info.start),
    };
    let mut event = SimulatorEvent::new(
        ProtocolId::SiemensS7,
        SimulatorEventKind::Request,
        format!("{operation:?} {} byte(s) at {target}", info.length),
    );
    event.operation = Some(operation);
    event.target = Some(target);
    event
}

fn simulator_store(
    memory_size: usize,
    configured_points: &[SimulatorDataPoint],
) -> Result<DataStore, SiemensS7SimulatorStartError> {
    let store = DataStore::new();
    for area_code in [
        area::PROCESS_INPUTS,
        area::PROCESS_OUTPUTS,
        area::MARKERS,
        area::DATA_BLOCK,
    ] {
        store.register_area(area_code, memory_size);
    }
    store.set_cpu_state(CpuState::Run);

    if !configured_points.is_empty() {
        for point in configured_points.iter().filter(|point| point.enabled) {
            apply_profile_point(&store, memory_size, point)?;
        }
        store.lock_area(area::PROCESS_INPUTS);
        return Ok(store);
    }

    let mut db1 = vec![0_u8; 16];
    db1[0] = 0b0000_0001;
    db1[1] = 42;
    db1[2..4].copy_from_slice(&1234_u16.to_be_bytes());
    db1[4..8].copy_from_slice(&21.5_f32.to_be_bytes());
    db1[8..12].copy_from_slice(&100_u32.to_be_bytes());
    db1[12..16].copy_from_slice(&(-900_i32).to_be_bytes());
    store.write_area(area::DATA_BLOCK, 1, 0, &db1);
    store.write_area(area::MARKERS, 0, 0, &[0b0000_0010, 7, 0, 9]);
    store.write_area(area::PROCESS_OUTPUTS, 0, 0, &[0, 10, 0, 20]);
    store.write_area(area::PROCESS_INPUTS, 0, 0, &[0b0000_0001, 11, 0, 22]);
    store.lock_area(area::PROCESS_INPUTS);
    Ok(store)
}

fn apply_profile_point(
    store: &DataStore,
    memory_size: usize,
    point: &SimulatorDataPoint,
) -> Result<(), SiemensS7SimulatorStartError> {
    let target = S7Target::parse(&point.target)
        .and_then(|target| target.with_data_type(Some(&point.data_type)))
        .map_err(|error| SiemensS7SimulatorStartError::Profile(error.to_string()))?;
    if usize::try_from(target.byte_offset).unwrap_or(usize::MAX) >= memory_size {
        return Err(SiemensS7SimulatorStartError::Profile(format!(
            "Siemens S7 point '{}' is outside configured memory",
            point.name
        )));
    }
    if target.data_type == S7DataType::Bool {
        let DataValue::Boolean(value) = point.value else {
            return Err(SiemensS7SimulatorStartError::Profile(format!(
                "Siemens S7 point '{}' requires a boolean value",
                point.name
            )));
        };
        let mut current = store
            .read_area(target.area.code(), target.db_number, target.byte_offset, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        let mask = 1_u8 << target.bit_offset;
        if value {
            current |= mask;
        } else {
            current &= !mask;
        }
        store.write_area(
            target.area.code(),
            target.db_number,
            target.byte_offset,
            &[current],
        );
        return Ok(());
    }
    let bytes = crate::value::encode_values(point.value.clone(), target.data_type)
        .map_err(|error| SiemensS7SimulatorStartError::Profile(error.to_string()))?;
    let end = usize::try_from(target.byte_offset)
        .ok()
        .and_then(|start| start.checked_add(bytes.len()))
        .ok_or_else(|| {
            SiemensS7SimulatorStartError::Profile(format!(
                "Siemens S7 point '{}' has an invalid range",
                point.name
            ))
        })?;
    if end > memory_size {
        return Err(SiemensS7SimulatorStartError::Profile(format!(
            "Siemens S7 point '{}' is outside configured memory",
            point.name
        )));
    }
    store.write_area(
        target.area.code(),
        target.db_number,
        target.byte_offset,
        &bytes,
    );
    Ok(())
}
