//! Immutable remote-write policy; local model generation does not pass this gate.
use super::{
    device_units, parse_profile_target, ModbusSimulatorConfig, ModbusSimulatorStartError,
    ProfileArea,
};
use rustman_iot_api::SimulatorPointAccess;
use std::{collections::HashMap, ops::Range};
use tokio_modbus::{ExceptionCode, Request};

pub(super) struct WritePolicy {
    protected: HashMap<(u8, ProfileArea), Vec<Range<usize>>>,
}

impl WritePolicy {
    pub(super) fn new(config: &ModbusSimulatorConfig) -> Result<Self, ModbusSimulatorStartError> {
        let units = device_units(config)?;
        let mut protected: HashMap<_, Vec<_>> = HashMap::new();
        for point in config
            .points
            .iter()
            .filter(|p| p.enabled && p.access == SimulatorPointAccess::ReadOnly)
        {
            let unit = if point.device_id.is_empty() {
                1
            } else {
                *units.get(point.device_id.as_str()).ok_or_else(|| {
                    ModbusSimulatorStartError::Profile("Unknown point device".into())
                })?
            };
            let (area, address) = parse_profile_target(&point.target)?;
            let count = match area {
                ProfileArea::Coil => 1,
                ProfileArea::HoldingRegister => crate::simulation::registers(point, &point.value)
                    .map_err(ModbusSimulatorStartError::Profile)?
                    .len(),
                _ => continue,
            };
            let start = usize::from(address);
            protected
                .entry((unit, area))
                .or_default()
                .push(start..start + count);
        }
        Ok(Self { protected })
    }

    pub(super) fn check(&self, unit: u8, request: &Request<'_>) -> Result<(), ExceptionCode> {
        let (area, address, count) = match request {
            Request::WriteSingleCoil(address, _) => (ProfileArea::Coil, *address, 1),
            Request::WriteMultipleCoils(address, values) => {
                (ProfileArea::Coil, *address, values.len())
            }
            Request::WriteSingleRegister(address, _) => (ProfileArea::HoldingRegister, *address, 1),
            Request::WriteMultipleRegisters(address, values) => {
                (ProfileArea::HoldingRegister, *address, values.len())
            }
            _ => return Ok(()),
        };
        if count == 0 {
            return Err(ExceptionCode::IllegalDataValue);
        }
        let start = usize::from(address);
        let end = start
            .checked_add(count)
            .filter(|end| *end <= 65536)
            .ok_or(ExceptionCode::IllegalDataAddress)?;
        // Validate the full range before the memory model can mutate any value.
        if self
            .protected
            .get(&(unit, area))
            .is_some_and(|ranges| ranges.iter().any(|r| start < r.end && r.start < end))
        {
            return Err(ExceptionCode::IllegalDataAddress);
        }
        Ok(())
    }
}
