//! Typed values over the existing shared register model, not Modbus framing.
mod values;
use crate::{
    simulator::{parse_profile_target, ProfileArea},
    ModbusMemory,
};
use rustman_iot_api::{DataValue, ProtocolId, SimulatorDataPoint, SimulatorDevice};
use rustman_iot_application::Point;
use rustman_iot_simulator::simulation::{ApplyFailure, SimulationTarget, TargetFuture};
use rustman_iot_api::simulation::{SimulationCapabilities, SimulationObservation};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
pub(crate) use values::registers;

struct Target {
    memories: Arc<HashMap<u8, ModbusMemory>>,
    units: HashMap<String, u8>,
}

pub(crate) fn target(
    memories: Arc<HashMap<u8, ModbusMemory>>,
    devices: &[SimulatorDevice],
) -> Result<Arc<dyn SimulationTarget>, String> {
    let mut units = HashMap::new();
    for d in devices.iter().filter(|d| d.enabled) {
        let unit = match d.options.get("unit_id") {
            Some(DataValue::Unsigned(n)) => u8::try_from(*n).ok(),
            None => d.id.parse().ok(),
            _ => None,
        }
        .filter(|n| *n != 0)
        .ok_or("Invalid simulator unit ID")?;
        units.insert(d.id.clone(), unit);
    }
    if units.is_empty() {
        units.insert("unit-1".into(), 1);
    }
    Ok(Arc::new(Target { memories, units }))
}

impl Target {
    fn unit(&self, point: &SimulatorDataPoint) -> Result<u8, String> {
        if point.device_id.is_empty() {
            Ok(1)
        } else {
            self.units
                .get(&point.device_id)
                .copied()
                .ok_or_else(|| "Unknown simulator device".into())
        }
    }
    fn resolve(&self, p: &SimulatorDataPoint) -> Result<(&ModbusMemory, ProfileArea, u16), String> {
        let memory = self
            .memories
            .get(&self.unit(p)?)
            .ok_or("Unavailable simulator unit")?;
        let (area, address) = parse_profile_target(&p.target).map_err(|e| e.to_string())?;
        Ok((memory, area, address))
    }
}

impl SimulationTarget for Target {
    fn capabilities(&self) -> SimulationCapabilities {
        SimulationCapabilities::for_protocol("modbus").expect("qualified built-in simulator")
    }
    fn validate(&self, points: &[SimulatorDataPoint]) -> Result<(), String> {
        let mut occupied = HashSet::new();
        for p in points {
            let (memory, area, address) = self.resolve(p)?;
            let quantity = match area {
                ProfileArea::Coil | ProfileArea::DiscreteInput => {
                    if p.data_type != "bool" || !matches!(p.value, DataValue::Boolean(_)) {
                        return Err("Bit areas require bool".into());
                    }
                    1
                }
                _ => registers(p, &p.value)?.len(),
            };
            if usize::from(address) + quantity > memory.size() {
                return Err("Point exceeds simulator memory".into());
            }
            for offset in 0..quantity {
                if !occupied.insert((self.unit(p)?, area, usize::from(address) + offset)) {
                    return Err(
                        "Overlapping simulator points, including aliases, are not allowed".into(),
                    );
                }
            }
        }
        Ok(())
    }

    fn apply<'a>(
        &'a self,
        p: &'a SimulatorDataPoint,
        value: DataValue,
    ) -> TargetFuture<'a, DataValue, ApplyFailure> {
        Box::pin(async move {
            let (memory, area, address) = self.resolve(p)?;
            match area {
                ProfileArea::Coil | ProfileArea::DiscreteInput => {
                    let DataValue::Boolean(value) = value else {
                        return Err("Expected bool".into());
                    };
                    if area == ProfileArea::Coil {
                        memory.write_coils(address, &[value]).await
                    } else {
                        memory.set_discrete_inputs(address, &[value]).await
                    }
                    .map_err(|e| e.to_string())?;
                    Ok(DataValue::Boolean(value))
                }
                _ => {
                    let words = registers(p, &value)?;
                    let applied = decode(p, words.clone())?;
                    if area == ProfileArea::InputRegister {
                        memory.set_input_registers(address, &words).await
                    } else {
                        memory.write_holding_registers(address, &words).await
                    }
                    .map_err(|e| e.to_string())?;
                    Ok(applied)
                }
            }
        })
    }

    fn read<'a>(&'a self, p: &'a SimulatorDataPoint) -> TargetFuture<'a, Option<SimulationObservation>> {
        Box::pin(async move {
            let (memory, area, address) = self.resolve(p)?;
            let value = match area {
                ProfileArea::Coil => DataValue::Boolean(
                    memory
                        .read_coils(address, 1)
                        .await
                        .map_err(|e| e.to_string())?[0],
                ),
                ProfileArea::DiscreteInput => DataValue::Boolean(
                    memory
                        .read_discrete_inputs(address, 1)
                        .await
                        .map_err(|e| e.to_string())?[0],
                ),
                _ => {
                    let quantity = u16::try_from(registers(p, &p.value)?.len())
                        .map_err(|_| "Invalid register width")?;
                    let words = if area == ProfileArea::InputRegister {
                        memory.read_input_registers(address, quantity).await
                    } else {
                        memory.read_holding_registers(address, quantity).await
                    }
                    .map_err(|e| e.to_string())?;
                    decode(p, words)?
                }
            };
            Ok(Some(value.into()))
        })
    }
}

fn decode(p: &SimulatorDataPoint, words: Vec<u16>) -> Result<DataValue, String> {
    let (order, swap) = values::layout(p)?;
    let point = Point {
        target: "holding:0".into(),
        data_type: p.data_type.clone(),
        word_order: order.into(),
        byte_swap: swap,
        ..Point::default()
    };
    let raw = DataValue::List(
        words
            .into_iter()
            .map(|w| DataValue::Unsigned(u64::from(w)))
            .collect(),
    );
    match point.decode(&ProtocolId::ModbusTcp, &raw)? {
        DataValue::List(mut values) if values.len() == 1 => {
            let value = values.remove(0);
            if matches!(value, DataValue::Float(n) if !n.is_finite()) {
                return Err("Non-finite value in the live register model".into());
            }
            Ok(value)
        }
        _ => Err("Invalid scalar decode".into()),
    }
}
