mod modbus_rtu;
mod simulation;
mod snmp_service;
mod snmp_notifications;
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::num::NonZeroU64;
use std::sync::Arc;

use rustman_iot_api::{
    BackendCommand, BackendFailure, BackendFailureKind, BackendOutcome, BackendRequest,
    BackendResponse, BackendResult, DataValue, Endpoint, ProtocolId, SimulatorEvent, SimulatorInfo,
    SimulatorProfile,
};
use rustman_iot_runtime::{RuntimeError, SessionRuntime};
use rustman_iot_simulator::FaultProfile;
use rustman_protocol_bacnet::{
    BacnetIpConnector, BacnetIpSimulator, BacnetIpSimulatorConfig, BacnetIpSimulatorStartError,
};
use rustman_protocol_ethernet_ip::{
    EthernetIpConnector, EthernetIpSimulator, EthernetIpSimulatorConfig,
    EthernetIpSimulatorStartError,
};
use rustman_protocol_fins::{
    OmronFinsConnector, OmronFinsSimulator, OmronFinsSimulatorConfig, OmronFinsSimulatorStartError,
};
use rustman_protocol_mc::{
    MitsubishiMcConnector, MitsubishiMcSimulator, MitsubishiMcSimulatorConfig,
    MitsubishiMcSimulatorStartError,
};
use rustman_protocol_modbus::{
    ModbusSimulator, ModbusSimulatorConfig, ModbusSimulatorStartError, ModbusTcpConnector,
};
use rustman_protocol_opcua::{
    OpcUaConnector, OpcUaSimulator, OpcUaSimulatorConfig, OpcUaSimulatorStartError,
    SIMULATOR_NAMESPACE,
};
use rustman_protocol_s7::{
    SiemensS7Connector, SiemensS7Simulator, SiemensS7SimulatorConfig, SiemensS7SimulatorStartError,
};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::RwLock;

pub struct Backend {
    runtime: Arc<SessionRuntime>,
    simulators: RwLock<HashMap<String, RunningSimulator>>,
    simulations: RwLock<HashMap<String, Arc<rustman_iot_simulator::simulation::SimulationRuntime>>>,
    service_changes: tokio::sync::Mutex<()>,
    snmp_receivers: RwLock<HashMap<String, Arc<rustman_protocol_snmp::notification::SnmpNotificationReceiver>>>,
    snmp_sends: tokio::sync::Semaphore,
}

enum RunningSimulator {
    Snmp(Arc<rustman_protocol_snmp::service::SnmpAgentService>),
    Dlt645(Arc<rustman_protocol_dlt645::Dlt645Simulator>),
    Iec104(Arc<rustman_protocol_iec104::Iec104Simulator>),
    BacnetIp {
        simulator: Arc<BacnetIpSimulator>,
        device_instance: u32,
    },
    EthernetIp(Arc<EthernetIpSimulator>),
    Modbus(Arc<ModbusSimulator>),
    ModbusRtu(Arc<rustman_protocol_modbus::ModbusRtuSimulator>),
    OpcUa(Arc<OpcUaSimulator>),
    SiemensS7(Arc<SiemensS7Simulator>),
    OmronFins {
        simulator: Arc<OmronFinsSimulator>,
        server_node: u8,
    },
    MitsubishiMc(Arc<MitsubishiMcSimulator>),
}

#[allow(clippy::new_without_default)]
impl Backend {
    pub async fn new() -> Self {
        let runtime = Arc::new(SessionRuntime::default());
        runtime.registry().register(Arc::new(rustman_protocol_dlt645::Dlt645Connector)).await;
        runtime.registry().register(Arc::new(rustman_protocol_iec104::Iec104Connector)).await;
        runtime
            .registry()
            .register(Arc::new(rustman_protocol_modbus::ModbusRtuConnector))
            .await;
        runtime
            .registry()
            .register(Arc::new(ModbusTcpConnector))
            .await;
        runtime
            .registry()
            .register(Arc::new(BacnetIpConnector))
            .await;
        runtime
            .registry()
            .register(Arc::new(EthernetIpConnector))
            .await;
        runtime.registry().register(Arc::new(OpcUaConnector)).await;
        runtime.registry().register(Arc::new(rustman_protocol_snmp::SnmpConnector)).await;
        runtime
            .registry()
            .register(Arc::new(SiemensS7Connector))
            .await;
        runtime
            .registry()
            .register(Arc::new(OmronFinsConnector))
            .await;
        runtime
            .registry()
            .register(Arc::new(MitsubishiMcConnector))
            .await;
        Self {
            runtime,
            simulators: RwLock::new(HashMap::new()),
            simulations: RwLock::new(HashMap::new()),
            service_changes: tokio::sync::Mutex::new(()),
            snmp_receivers: RwLock::new(HashMap::new()),
            snmp_sends: tokio::sync::Semaphore::new(4),
        }
    }

    pub async fn handle(&self, command: BackendCommand) -> BackendOutcome {
        match self.try_handle(command).await {
            Ok(result) => BackendOutcome::Ok(result),
            Err(failure) => BackendOutcome::Error(failure),
        }
    }

    async fn try_handle(&self, command: BackendCommand) -> Result<BackendResult, BackendFailure> {
        match command {
            BackendCommand::ListProtocols => Ok(BackendResult::Protocols(
                self.runtime.registry().registered_protocols().await,
            )),
            BackendCommand::GetSimulationSnapshot { simulator_id } => {
                self.simulation_snapshot(&simulator_id).await
            }
            BackendCommand::ControlSimulation { simulator_id, control } => {
                self.control_simulation(&simulator_id, control).await
            }
            BackendCommand::Connect { protocol, options } => self
                .runtime
                .connect(protocol, options)
                .await
                .map(|session_id| BackendResult::Connected { session_id })
                .map_err(|error| runtime_failure(&error)),
            BackendCommand::Execute {
                session_id,
                request,
            } => self
                .runtime
                .execute(&session_id, request)
                .await
                .map(BackendResult::Operation)
                .map_err(|error| runtime_failure(&error)),
            BackendCommand::Disconnect { session_id } => self
                .runtime
                .disconnect(&session_id)
                .await
                .map(|()| BackendResult::Disconnected)
                .map_err(|error| runtime_failure(&error)),
            BackendCommand::StartSimulator {
                protocol,
                bind,
                options,
            } => self.start_simulator(protocol, &bind, &options).await,
            BackendCommand::StartConfiguredSimulator { profile } => {
                self.start_configured_simulator(profile).await
            }
            BackendCommand::StartSnmpAgent { config } => self.start_snmp_agent(config).await,
            BackendCommand::StartSnmpReceiver { config } => self.start_snmp_receiver(config).await,
            BackendCommand::GetSnmpNotifications { receiver_id, after_sequence } => self.snmp_notifications(&receiver_id, after_sequence).await,
            BackendCommand::StopSnmpReceiver { receiver_id } => self.stop_snmp_receiver(&receiver_id).await,
            BackendCommand::SendSnmpNotification { config } => self.send_snmp_notification(config).await,
            BackendCommand::UpdateSnmpAgentValue { simulator_id, oid, value } => {
                self.update_snmp_agent(&simulator_id, &oid, value).await
            }
            BackendCommand::GetSnmpAgentPoints { simulator_id } => {
                self.snmp_agent_points(&simulator_id).await
            }
            BackendCommand::StopSimulator { simulator_id } => {
                self.stop_simulator(&simulator_id).await
            }
            BackendCommand::ListSimulatorEvents {
                simulator_id,
                after_sequence,
                limit,
            } => {
                self.simulator_events(&simulator_id, after_sequence, limit)
                    .await
            }
            BackendCommand::ListSimulators => {
                let mut simulators = self
                    .simulators
                    .read()
                    .await
                    .iter()
                    .map(|(id, simulator)| simulator.info(id))
                    .collect::<Vec<_>>();
                simulators.sort_by(|left, right| left.id.cmp(&right.id));
                Ok(BackendResult::Simulators(simulators))
            }
        }
    }

    async fn start_simulator(
        &self,
        protocol: ProtocolId,
        bind: &str,
        options: &BTreeMap<String, DataValue>,
    ) -> Result<BackendResult, BackendFailure> {
        self.start_configured_simulator(SimulatorProfile {
            protocol,
            bind: bind.to_string(),
            options: options.clone(),
            devices: Vec::new(),
            points: Vec::new(),
        })
        .await
    }

    async fn start_configured_simulator_inner(
        &self,
        profile: SimulatorProfile,
    ) -> Result<BackendResult, BackendFailure> {
        profile
            .validate()
            .map_err(|message| BackendFailure::new(BackendFailureKind::InvalidRequest, message))?;
        if profile.protocol == ProtocolId::ModbusRtu {
            return self.start_rtu_simulator(profile).await;
        }
        if profile.protocol == ProtocolId::Dlt645 {
            let simulator = Arc::new(rustman_protocol_dlt645::Dlt645Simulator::start(profile).await
                .map_err(|message| BackendFailure::new(BackendFailureKind::InvalidRequest, message))?);
            let id = format!("dlt645-{}", simulator.endpoint().authority());
            let running = RunningSimulator::Dlt645(simulator);
            let info = running.info(&id);
            self.simulators.write().await.insert(id, running);
            return Ok(BackendResult::SimulatorStarted(info));
        }
        let bind = profile.bind.parse::<SocketAddr>().map_err(|error| {
            BackendFailure::new(BackendFailureKind::InvalidRequest, error.to_string())
        })?;
        match profile.protocol {
            ProtocolId::Snmp => Err(BackendFailure::new(BackendFailureKind::InvalidRequest,
                "SNMP agents require the typed start command with runtime-only credentials")),
            ProtocolId::Dlt645 => Err(BackendFailure::new(BackendFailureKind::InvalidRequest,
                "DL/T 645 profiles use the typed service entry point")),
            ProtocolId::Iec104 => {
                let simulator = Arc::new(rustman_protocol_iec104::Iec104Simulator::start(profile).await
                    .map_err(|message| BackendFailure::new(BackendFailureKind::InvalidRequest, message))?);
                let id = format!("iec104-{}", simulator.address());
                let running = RunningSimulator::Iec104(simulator);
                let info = running.info(&id);
                self.simulators.write().await.insert(id, running);
                Ok(BackendResult::SimulatorStarted(info))
            }
            ProtocolId::BacnetIp => {
                self.start_bacnet_ip_simulator(bind, &profile.options, profile.points)
                    .await
            }
            ProtocolId::EthernetIp => self.start_ethernet_ip_simulator(bind, profile.points).await,
            ProtocolId::ModbusTcp => {
                self.start_modbus_simulator(bind, &profile.options, profile.devices, profile.points)
                    .await
            }
            ProtocolId::OpcUa => {
                self.start_opcua_simulator(bind, &profile.options, profile.points)
                    .await
            }
            ProtocolId::SiemensS7 => {
                self.start_siemens_s7_simulator(bind, &profile.options, profile.points)
                    .await
            }
            ProtocolId::OmronFins => {
                self.start_omron_fins_simulator(bind, &profile.options, profile.points)
                    .await
            }
            ProtocolId::MitsubishiMc => {
                self.start_mitsubishi_mc_simulator(bind, &profile.options, profile.points)
                    .await
            }
            protocol @ ProtocolId::ModbusRtu => Err(BackendFailure::new(
                BackendFailureKind::UnsupportedProtocol,
                format!("local simulator for {protocol} is not implemented"),
            )),
        }
    }

    async fn start_bacnet_ip_simulator(
        &self,
        bind: SocketAddr,
        options: &BTreeMap<String, DataValue>,
        points: Vec<rustman_iot_api::SimulatorDataPoint>,
    ) -> Result<BackendResult, BackendFailure> {
        let device_instance = option_u64(options, "device_instance", 389_001)?;
        let device_instance = u32::try_from(device_instance).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "device_instance must fit in a 32-bit unsigned integer",
            )
        })?;
        let simulator = Arc::new(
            BacnetIpSimulator::start(BacnetIpSimulatorConfig {
                bind,
                device_instance,
                points,
            })
            .await
            .map_err(|error| bacnet_ip_simulator_failure(&error))?,
        );
        let id = format!("bacnet-ip-{}", simulator.address());
        let info = bacnet_ip_simulator_info(&id, simulator.address(), device_instance);
        self.simulators.write().await.insert(
            id,
            RunningSimulator::BacnetIp {
                simulator,
                device_instance,
            },
        );
        Ok(BackendResult::SimulatorStarted(info))
    }

    async fn start_ethernet_ip_simulator(
        &self,
        bind: SocketAddr,
        points: Vec<rustman_iot_api::SimulatorDataPoint>,
    ) -> Result<BackendResult, BackendFailure> {
        let simulator = Arc::new(
            EthernetIpSimulator::start(EthernetIpSimulatorConfig { bind, points })
                .await
                .map_err(|error| ethernet_ip_simulator_failure(&error))?,
        );
        let id = format!("ethernet-ip-{}", simulator.address());
        let info = ethernet_ip_simulator_info(&id, simulator.address());
        self.simulators
            .write()
            .await
            .insert(id, RunningSimulator::EthernetIp(simulator));
        Ok(BackendResult::SimulatorStarted(info))
    }

    async fn start_modbus_simulator(
        &self,
        bind: SocketAddr,
        options: &BTreeMap<String, DataValue>,
        devices: Vec<rustman_iot_api::SimulatorDevice>,
        points: Vec<rustman_iot_api::SimulatorDataPoint>,
    ) -> Result<BackendResult, BackendFailure> {
        let memory_size = option_u64(options, "memory_size", 65_536)?;
        let memory_size = usize::try_from(memory_size).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "memory_size exceeds this platform's addressable size",
            )
        })?;
        let response_delay_ms = option_u64(options, "response_delay_ms", 0)?;
        let reject_every = match option_optional_u64(options, "reject_every")? {
            None => None,
            Some(value) => Some(NonZeroU64::new(value).ok_or_else(|| {
                BackendFailure::new(
                    BackendFailureKind::InvalidRequest,
                    "reject_every must be greater than zero",
                )
            })?),
        };
        let simulator = Arc::new(
            ModbusSimulator::start(ModbusSimulatorConfig {
                bind,
                memory_size,
                devices,
                points,
                fault_profile: FaultProfile {
                    response_delay_ms,
                    reject_every,
                },
                ..ModbusSimulatorConfig::default()
            })
            .await
            .map_err(|error| modbus_simulator_failure(&error))?,
        );
        let id = format!("modbus-tcp-{}", simulator.address());
        let info = modbus_simulator_info(&id, simulator.address());
        self.simulators
            .write()
            .await
            .insert(id, RunningSimulator::Modbus(simulator));
        Ok(BackendResult::SimulatorStarted(info))
    }

    async fn start_opcua_simulator(
        &self,
        bind: SocketAddr,
        options: &BTreeMap<String, DataValue>,
        points: Vec<rustman_iot_api::SimulatorDataPoint>,
    ) -> Result<BackendResult, BackendFailure> {
        let endpoint_path = option_text(options, "endpoint_path", "/")?;
        if options.keys().any(|key| key != "endpoint_path") {
            return Err(BackendFailure::new(BackendFailureKind::InvalidRequest,
                "OPC UA service options support endpoint_path only; configure generation and bad_every on individual points"));
        }
        let simulator = Arc::new(
            OpcUaSimulator::start(OpcUaSimulatorConfig {
                bind,
                endpoint_path,
                points,
            })
            .await
            .map_err(|error| opcua_simulator_failure(&error))?,
        );
        let id = format!("opc-ua-{}", simulator.address());
        let info = opcua_simulator_info(&id, &simulator);
        self.simulators
            .write()
            .await
            .insert(id, RunningSimulator::OpcUa(simulator));
        Ok(BackendResult::SimulatorStarted(info))
    }

    async fn start_siemens_s7_simulator(
        &self,
        bind: SocketAddr,
        options: &BTreeMap<String, DataValue>,
        points: Vec<rustman_iot_api::SimulatorDataPoint>,
    ) -> Result<BackendResult, BackendFailure> {
        let memory_size = option_u64(options, "memory_size", 65_536)?;
        let memory_size = usize::try_from(memory_size).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "memory_size exceeds this platform's addressable size",
            )
        })?;
        let max_connections = option_u64(options, "max_connections", 8)?;
        let max_connections = usize::try_from(max_connections).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "max_connections exceeds this platform's addressable size",
            )
        })?;
        let simulator = Arc::new(
            SiemensS7Simulator::start(SiemensS7SimulatorConfig {
                bind,
                memory_size,
                max_connections,
                points,
            })
            .await
            .map_err(|error| siemens_s7_simulator_failure(&error))?,
        );
        let id = format!("siemens-s7-{}", simulator.address());
        let info = siemens_s7_simulator_info(&id, simulator.address());
        self.simulators
            .write()
            .await
            .insert(id, RunningSimulator::SiemensS7(simulator));
        Ok(BackendResult::SimulatorStarted(info))
    }

    async fn start_omron_fins_simulator(
        &self,
        bind: SocketAddr,
        options: &BTreeMap<String, DataValue>,
        points: Vec<rustman_iot_api::SimulatorDataPoint>,
    ) -> Result<BackendResult, BackendFailure> {
        let memory_words = option_u64(options, "memory_words", 65_536)?;
        let memory_words = usize::try_from(memory_words).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "memory_words exceeds this platform's addressable size",
            )
        })?;
        let max_connections = option_u64(options, "max_connections", 8)?;
        let max_connections = usize::try_from(max_connections).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "max_connections exceeds this platform's addressable size",
            )
        })?;
        let server_node = option_u64(options, "server_node", 1)?;
        let server_node = u8::try_from(server_node).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "server_node must fit in an unsigned 8-bit integer",
            )
        })?;
        let simulator = Arc::new(
            OmronFinsSimulator::start(OmronFinsSimulatorConfig {
                bind,
                memory_words,
                max_connections,
                server_node,
                points,
            })
            .await
            .map_err(|error| omron_fins_simulator_failure(&error))?,
        );
        let id = format!("omron-fins-{}", simulator.address());
        let info = omron_fins_simulator_info(&id, simulator.address(), server_node);
        self.simulators.write().await.insert(
            id,
            RunningSimulator::OmronFins {
                simulator,
                server_node,
            },
        );
        Ok(BackendResult::SimulatorStarted(info))
    }

    async fn start_mitsubishi_mc_simulator(
        &self,
        bind: SocketAddr,
        options: &BTreeMap<String, DataValue>,
        points: Vec<rustman_iot_api::SimulatorDataPoint>,
    ) -> Result<BackendResult, BackendFailure> {
        let memory_points = option_u64(options, "memory_points", 65_536)?;
        let memory_points = usize::try_from(memory_points).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "memory_points exceeds this platform's addressable size",
            )
        })?;
        let max_connections = option_u64(options, "max_connections", 8)?;
        let max_connections = usize::try_from(max_connections).map_err(|_| {
            BackendFailure::new(
                BackendFailureKind::InvalidRequest,
                "max_connections exceeds this platform's addressable size",
            )
        })?;
        let simulator = Arc::new(
            MitsubishiMcSimulator::start(MitsubishiMcSimulatorConfig {
                bind,
                memory_points,
                max_connections,
                points,
            })
            .await
            .map_err(|error| mitsubishi_mc_simulator_failure(&error))?,
        );
        let id = format!("mitsubishi-mc-{}", simulator.address());
        let info = mitsubishi_mc_simulator_info(&id, simulator.address());
        self.simulators
            .write()
            .await
            .insert(id, RunningSimulator::MitsubishiMc(simulator));
        Ok(BackendResult::SimulatorStarted(info))
    }

    async fn stop_simulator(&self, simulator_id: &str) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        self.stop_simulator_inner(simulator_id).await
    }

    async fn stop_simulator_inner(&self, simulator_id: &str) -> Result<BackendResult, BackendFailure> {
        let runtime = self.simulations.write().await.remove(simulator_id);
        let simulation_error = if let Some(runtime) = runtime {
            runtime.shutdown().await.err()
        } else { None };
        let simulator = self
            .simulators
            .write()
            .await
            .remove(simulator_id)
            .ok_or_else(|| {
                BackendFailure::new(
                    BackendFailureKind::SimulatorUnavailable,
                    format!("simulator {simulator_id} does not exist"),
                )
            })?;
        simulator.shutdown().await.map_err(|error| {
            BackendFailure::new(BackendFailureKind::Internal, error.to_string())
        })?;
        if let Some(error) = simulation_error {
            return Err(BackendFailure::new(BackendFailureKind::Internal, error));
        }
        Ok(BackendResult::SimulatorStopped)
    }

    async fn simulator_events(
        &self,
        simulator_id: &str,
        after_sequence: u64,
        limit: usize,
    ) -> Result<BackendResult, BackendFailure> {
        let simulators = self.simulators.read().await;
        let simulator = simulators.get(simulator_id).ok_or_else(|| {
            BackendFailure::new(
                BackendFailureKind::SimulatorUnavailable,
                format!("simulator {simulator_id} does not exist"),
            )
        })?;
        Ok(BackendResult::SimulatorEvents(
            simulator.events_after(after_sequence, limit.clamp(1, 256)),
        ))
    }

    /// Stops all simulators before process shutdown.
    pub async fn shutdown(&self) {
        let _change = self.service_changes.lock().await;
        self.shutdown_snmp_receivers().await;
        let simulations = self.simulations.write().await.drain().map(|(_, runtime)| runtime).collect::<Vec<_>>();
        for runtime in simulations {
            if let Err(error) = runtime.shutdown().await { tracing::warn!(%error, "failed to stop simulation worker"); }
        }
        let simulators = self
            .simulators
            .write()
            .await
            .drain()
            .map(|(_, simulator)| simulator)
            .collect::<Vec<_>>();
        for simulator in simulators {
            if let Err(error) = simulator.shutdown().await {
                tracing::warn!(%error, "failed to stop simulator during backend shutdown");
            }
        }
    }
}

impl RunningSimulator {
    fn info(&self, id: &str) -> SimulatorInfo {
        match self {
            Self::Snmp(simulator) => SimulatorInfo { id: id.into(), protocol: ProtocolId::Snmp,
                endpoint: Endpoint::new(simulator.address().ip().to_string(), simulator.address().port()) },
            Self::Dlt645(simulator) => SimulatorInfo { id: id.into(), protocol: ProtocolId::Dlt645, endpoint: simulator.endpoint() },
            Self::Iec104(simulator) => SimulatorInfo { id: id.into(), protocol: ProtocolId::Iec104,
                endpoint: Endpoint::new(simulator.address().ip().to_string(), simulator.address().port()) },
            Self::BacnetIp {
                simulator,
                device_instance,
            } => bacnet_ip_simulator_info(id, simulator.address(), *device_instance),
            Self::EthernetIp(simulator) => ethernet_ip_simulator_info(id, simulator.address()),
            Self::Modbus(simulator) => modbus_simulator_info(id, simulator.address()),
            Self::ModbusRtu(simulator) => modbus_rtu::info(id, simulator),
            Self::OpcUa(simulator) => opcua_simulator_info(id, simulator),
            Self::SiemensS7(simulator) => siemens_s7_simulator_info(id, simulator.address()),
            Self::OmronFins {
                simulator,
                server_node,
            } => omron_fins_simulator_info(id, simulator.address(), *server_node),
            Self::MitsubishiMc(simulator) => mitsubishi_mc_simulator_info(id, simulator.address()),
        }
    }

    fn events_after(&self, after_sequence: u64, limit: usize) -> Vec<SimulatorEvent> {
        match self {
            Self::Dlt645(simulator) => simulator.events_after(after_sequence, limit),
            Self::Iec104(simulator) => simulator.events_after(after_sequence, limit),
            Self::EthernetIp(simulator) => simulator.events_after(after_sequence, limit),
            Self::Modbus(simulator) => simulator.events_after(after_sequence, limit),
            Self::ModbusRtu(simulator) => simulator.events_after(after_sequence, limit),
            Self::SiemensS7(simulator) => simulator.events_after(after_sequence, limit),
            Self::OmronFins { simulator, .. } => simulator.events_after(after_sequence, limit),
            Self::MitsubishiMc(simulator) => simulator.events_after(after_sequence, limit),
            Self::BacnetIp { .. } | Self::OpcUa(_) | Self::Snmp(_) => Vec::new(),
        }
    }

    async fn shutdown(&self) -> Result<(), rustman_iot_simulator::SimulatorError> {
        match self {
            Self::Snmp(simulator) => simulator.shutdown().await.map_err(rustman_iot_simulator::SimulatorError::Task),
            Self::Dlt645(simulator) => simulator.shutdown().await.map_err(rustman_iot_simulator::SimulatorError::Task),
            Self::Iec104(simulator) => simulator.shutdown().await.map_err(rustman_iot_simulator::SimulatorError::Task),
            Self::BacnetIp { simulator, .. } => simulator.shutdown().await,
            Self::EthernetIp(simulator) => simulator.shutdown().await,
            Self::Modbus(simulator) => simulator.shutdown().await,
            Self::ModbusRtu(simulator) => simulator.shutdown().await,
            Self::OpcUa(simulator) => simulator.shutdown().await,
            Self::SiemensS7(simulator) => simulator.shutdown().await,
            Self::OmronFins { simulator, .. } => simulator.shutdown().await,
            Self::MitsubishiMc(simulator) => simulator.shutdown().await,
        }
    }
}

fn bacnet_ip_simulator_info(id: &str, address: SocketAddr, device_instance: u32) -> SimulatorInfo {
    let mut endpoint = Endpoint::new(address.ip().to_string(), address.port());
    endpoint
        .options
        .insert("device_instance".into(), device_instance.to_string());
    endpoint.options.insert(
        "sample_objects".into(),
        "analog-value:1,analog-value:2,binary-value:1,integer-value:1,character-string-value:1"
            .into(),
    );
    SimulatorInfo {
        id: id.into(),
        protocol: ProtocolId::BacnetIp,
        endpoint,
    }
}

fn ethernet_ip_simulator_info(id: &str, address: SocketAddr) -> SimulatorInfo {
    let mut endpoint = Endpoint::new(address.ip().to_string(), address.port());
    endpoint.options.insert(
        "sample_tags".into(),
        "Counter,Enabled,Temperature,Pressure,Message".into(),
    );
    SimulatorInfo {
        id: id.into(),
        protocol: ProtocolId::EthernetIp,
        endpoint,
    }
}

fn siemens_s7_simulator_info(id: &str, address: SocketAddr) -> SimulatorInfo {
    let mut endpoint = Endpoint::new(address.ip().to_string(), address.port());
    endpoint.options.insert("rack".into(), "0".into());
    endpoint.options.insert("slot".into(), "2".into());
    endpoint
        .options
        .insert("connection_type".into(), "1".into());
    endpoint.options.insert(
        "sample_addresses".into(),
        "DB1.DBX0.0,DB1.DBB1,DB1.DBW2,DB1.DBD4,DB1.DBD8,DB1.DBD12,M0.1,QB1,IB1".into(),
    );
    SimulatorInfo {
        id: id.into(),
        protocol: ProtocolId::SiemensS7,
        endpoint,
    }
}

fn omron_fins_simulator_info(id: &str, address: SocketAddr, server_node: u8) -> SimulatorInfo {
    let mut endpoint = Endpoint::new(address.ip().to_string(), address.port());
    endpoint.options.insert("source_node".into(), "11".into());
    endpoint
        .options
        .insert("destination_node".into(), server_node.to_string());
    endpoint.options.insert("unit".into(), "0".into());
    endpoint.options.insert("word_order".into(), "CDAB".into());
    endpoint.options.insert(
        "sample_addresses".into(),
        "D100,D102,D104,D106,CIO0.1,W10.3,H20.0,A0,E0.100".into(),
    );
    SimulatorInfo {
        id: id.into(),
        protocol: ProtocolId::OmronFins,
        endpoint,
    }
}

fn mitsubishi_mc_simulator_info(id: &str, address: SocketAddr) -> SimulatorInfo {
    let mut endpoint = Endpoint::new(address.ip().to_string(), address.port());
    endpoint
        .options
        .insert("plc_profile".into(), "melsec:qnu".into());
    endpoint.options.insert("frame".into(), "3E".into());
    endpoint.options.insert("network".into(), "0".into());
    endpoint.options.insert("station".into(), "255".into());
    endpoint.options.insert("module_io".into(), "0x03FF".into());
    endpoint.options.insert("multidrop".into(), "0".into());
    endpoint.options.insert(
        "sample_addresses".into(),
        "D100,D102,D104,W10,M0,M1,M2,X10".into(),
    );
    SimulatorInfo {
        id: id.into(),
        protocol: ProtocolId::MitsubishiMc,
        endpoint,
    }
}

/// Serves newline-delimited backend requests until the input stream closes.
///
/// # Errors
///
/// Returns an error when reading, encoding, or writing a transport message fails.
pub async fn serve<R, W>(backend: Arc<Backend>, mut reader: R, mut writer: W) -> std::io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let response = match serde_json::from_str::<BackendRequest>(&line) {
            Ok(request) => BackendResponse {
                id: request.id,
                outcome: backend.handle(request.command).await,
            },
            Err(error) => BackendResponse {
                id: 0,
                outcome: BackendOutcome::Error(BackendFailure::new(
                    BackendFailureKind::InvalidRequest,
                    error.to_string(),
                )),
            },
        };
        let mut encoded = serde_json::to_vec(&response).map_err(std::io::Error::other)?;
        encoded.push(b'\n');
        writer.write_all(&encoded).await?;
        writer.flush().await?;
    }
}

fn modbus_simulator_info(id: &str, address: SocketAddr) -> SimulatorInfo {
    SimulatorInfo {
        id: id.into(),
        protocol: ProtocolId::ModbusTcp,
        endpoint: Endpoint::new(address.ip().to_string(), address.port()),
    }
}

fn opcua_simulator_info(id: &str, simulator: &OpcUaSimulator) -> SimulatorInfo {
    let mut endpoint = Endpoint::new(
        simulator.address().ip().to_string(),
        simulator.address().port(),
    );
    endpoint
        .options
        .insert("path".into(), simulator.endpoint_path().into());
    endpoint.options.insert(
        "namespace_index".into(),
        simulator.namespace_index().to_string(),
    );
    endpoint
        .options
        .insert("namespace_uri".into(), SIMULATOR_NAMESPACE.into());
    SimulatorInfo {
        id: id.into(),
        protocol: ProtocolId::OpcUa,
        endpoint,
    }
}

fn option_u64(
    options: &BTreeMap<String, DataValue>,
    key: &str,
    default: u64,
) -> Result<u64, BackendFailure> {
    option_optional_u64(options, key).map(|value| value.unwrap_or(default))
}

fn option_optional_u64(
    options: &BTreeMap<String, DataValue>,
    key: &str,
) -> Result<Option<u64>, BackendFailure> {
    match options.get(key) {
        None => Ok(None),
        Some(DataValue::Unsigned(value)) => Ok(Some(*value)),
        Some(_) => Err(BackendFailure::new(
            BackendFailureKind::InvalidRequest,
            format!("{key} must be an unsigned integer"),
        )),
    }
}

fn option_text(
    options: &BTreeMap<String, DataValue>,
    key: &str,
    default: &str,
) -> Result<String, BackendFailure> {
    match options.get(key) {
        None => Ok(default.into()),
        Some(DataValue::Text(value)) => Ok(value.clone()),
        Some(_) => Err(BackendFailure::new(
            BackendFailureKind::InvalidRequest,
            format!("{key} must be text"),
        )),
    }
}

fn modbus_simulator_failure(error: &ModbusSimulatorStartError) -> BackendFailure {
    let kind = match error {
        ModbusSimulatorStartError::Memory(_) | ModbusSimulatorStartError::Profile(_) => {
            BackendFailureKind::InvalidRequest
        }
        ModbusSimulatorStartError::Io(_) => BackendFailureKind::Internal,
    };
    BackendFailure::new(kind, error.to_string())
}

fn opcua_simulator_failure(error: &OpcUaSimulatorStartError) -> BackendFailure {
    let kind = match error {
        OpcUaSimulatorStartError::Build(_) => BackendFailureKind::InvalidRequest,
        OpcUaSimulatorStartError::Bind(_) => BackendFailureKind::Internal,
    };
    BackendFailure::new(kind, error.to_string())
}

fn ethernet_ip_simulator_failure(error: &EthernetIpSimulatorStartError) -> BackendFailure {
    let kind = match error {
        EthernetIpSimulatorStartError::Profile(_) => BackendFailureKind::InvalidRequest,
        EthernetIpSimulatorStartError::Bind(_) => BackendFailureKind::Internal,
    };
    BackendFailure::new(kind, error.to_string())
}

fn bacnet_ip_simulator_failure(error: &BacnetIpSimulatorStartError) -> BackendFailure {
    let kind =
        match error {
            BacnetIpSimulatorStartError::Ipv6Unsupported
            | BacnetIpSimulatorStartError::Object(_) => BackendFailureKind::InvalidRequest,
            BacnetIpSimulatorStartError::Start(_)
            | BacnetIpSimulatorStartError::InvalidLocalMac => BackendFailureKind::Internal,
        };
    BackendFailure::new(kind, error.to_string())
}

fn siemens_s7_simulator_failure(error: &SiemensS7SimulatorStartError) -> BackendFailure {
    let kind = match error {
        SiemensS7SimulatorStartError::EmptyMemory
        | SiemensS7SimulatorStartError::EmptyConnectionLimit
        | SiemensS7SimulatorStartError::Profile(_) => BackendFailureKind::InvalidRequest,
        SiemensS7SimulatorStartError::Start(_) => BackendFailureKind::Internal,
    };
    BackendFailure::new(kind, error.to_string())
}

fn omron_fins_simulator_failure(error: &OmronFinsSimulatorStartError) -> BackendFailure {
    let kind = match error {
        OmronFinsSimulatorStartError::InvalidMemory
        | OmronFinsSimulatorStartError::EmptyConnectionLimit
        | OmronFinsSimulatorStartError::InvalidServerNode
        | OmronFinsSimulatorStartError::Profile(_) => BackendFailureKind::InvalidRequest,
        OmronFinsSimulatorStartError::Start(_) => BackendFailureKind::Internal,
    };
    BackendFailure::new(kind, error.to_string())
}

fn mitsubishi_mc_simulator_failure(error: &MitsubishiMcSimulatorStartError) -> BackendFailure {
    let kind = match error {
        MitsubishiMcSimulatorStartError::InvalidMemory
        | MitsubishiMcSimulatorStartError::EmptyConnectionLimit
        | MitsubishiMcSimulatorStartError::Profile(_) => BackendFailureKind::InvalidRequest,
        MitsubishiMcSimulatorStartError::Start(_) => BackendFailureKind::Internal,
    };
    BackendFailure::new(kind, error.to_string())
}

fn runtime_failure(error: &RuntimeError) -> BackendFailure {
    let kind = match error {
        RuntimeError::TransientConnection(_) => BackendFailureKind::TransientConnection,
        RuntimeError::ProtocolUnavailable(_) => BackendFailureKind::UnsupportedProtocol,
        RuntimeError::SessionUnavailable(_) => BackendFailureKind::SessionUnavailable,
        RuntimeError::Connection(_) => BackendFailureKind::Connection,
        RuntimeError::Operation(_) => BackendFailureKind::Operation,
        RuntimeError::Timeout => BackendFailureKind::Timeout,
    };
    BackendFailure::new(kind, error.to_string())
}
