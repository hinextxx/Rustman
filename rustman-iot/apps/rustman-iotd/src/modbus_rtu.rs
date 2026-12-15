use super::{modbus_simulator_failure, option_u64, Backend, RunningSimulator};
use rustman_iot_api::{
    BackendFailure, BackendFailureKind, BackendResult, DataValue, Endpoint, ProtocolId,
    SerialSettings, SimulatorInfo, SimulatorProfile,
};
use rustman_protocol_modbus::{ModbusRtuSimulator, ModbusSimulatorConfig};
use std::{collections::BTreeMap, sync::Arc};

impl Backend {
    pub(super) async fn start_rtu_simulator(
        &self,
        profile: SimulatorProfile,
    ) -> Result<BackendResult, BackendFailure> {
        let mut options = BTreeMap::from([("device".into(), profile.bind)]);
        for key in ["baud_rate", "parity", "stop_bits", "virtual_port"] {
            if let Some(value) = profile.options.get(key) {
                if let DataValue::Text(value) = value {
                    options.insert(key.into(), value.clone());
                } else {
                    return Err(invalid(format!("Serial setting {key} must be text")));
                }
            }
        }
        let settings = SerialSettings::from_options(&options).map_err(invalid)?;
        let memory_size = option_u64(&profile.options, "memory_size", 65_536)?;
        if !(1..=65_536).contains(&memory_size) {
            return Err(invalid("Memory size must be 1-65536".into()));
        }
        let delay = option_u64(&profile.options, "response_delay_ms", 0)?;
        if delay > 30_000 {
            return Err(invalid("Response delay must be at most 30000 ms".into()));
        }
        let reject_every = super::option_optional_u64(&profile.options, "reject_every")?
            .map(|value| {
                std::num::NonZeroU64::new(value)
                    .ok_or_else(|| invalid("Rejection interval must be positive".into()))
            })
            .transpose()?;
        let simulator = Arc::new(
            ModbusRtuSimulator::start(
                settings,
                ModbusSimulatorConfig {
                    memory_size: usize::try_from(memory_size).expect("bounded memory size"),
                    devices: profile.devices,
                    points: profile.points,
                    fault_profile: rustman_iot_simulator::FaultProfile {
                        response_delay_ms: delay,
                        reject_every,
                    },
                    ..ModbusSimulatorConfig::default()
                },
            )
            .await
            .map_err(|error| modbus_simulator_failure(&error))?,
        );
        let id = format!("modbus-rtu-{}", simulator.settings().device);
        let result = info(&id, &simulator);
        self.simulators
            .write()
            .await
            .insert(id, RunningSimulator::ModbusRtu(simulator));
        Ok(BackendResult::SimulatorStarted(result))
    }
}

pub(super) fn info(id: &str, simulator: &ModbusRtuSimulator) -> SimulatorInfo {
    SimulatorInfo {
        id: id.into(),
        protocol: ProtocolId::ModbusRtu,
        endpoint: Endpoint {
            host: String::new(),
            port: 0,
            options: simulator.settings().options(),
        },
    }
}
fn invalid(message: String) -> BackendFailure {
    BackendFailure::new(BackendFailureKind::InvalidRequest, message)
}
