use super::model::{point_data, Model};
use rustman_iot_api::{
    simulation::{SimulationCapabilities, SimulationObservation, SimulationRule},
    DataValue, SimulatorDataPoint,
};
use rustman_iot_simulator::simulation::{ApplyFailure, SimulationTarget, TargetFuture};
use std::{collections::HashSet, sync::Arc};

pub(super) struct Target {
    pub model: Arc<Model>,
    pub points: Vec<SimulatorDataPoint>,
}

fn decoded(p: &SimulatorDataPoint, raw: Vec<u8>) -> Result<DataValue, String> {
    if p.data_type == "float64" {
        let scaled = proto_common::bcd::decode(&raw).map_err(|e| e.to_string())?;
        Ok(DataValue::Float(
            f64::from(u32::try_from(scaled).map_err(|e| e.to_string())?) / 100.,
        ))
    } else {
        Ok(DataValue::Bytes(raw))
    }
}

impl SimulationTarget for Target {
    fn capabilities(&self) -> SimulationCapabilities {
        SimulationCapabilities::for_protocol("dlt645").expect("qualified meter target")
    }
    fn validate(&self, points: &[SimulatorDataPoint]) -> Result<(), String> {
        let mut occupied = HashSet::new();
        for p in points {
            let (key, raw) = point_data(p)?;
            let original = self
                .points
                .iter()
                .find(|o| o.enabled && o.id == p.id)
                .ok_or("Unknown meter fixture point")?;
            let (old_key, old_raw) = point_data(original)?;
            if key != old_key || raw.len() != old_raw.len() || p.data_type != original.data_type {
                return Err("Live updates cannot retarget or resize a meter point".into());
            }
            if !occupied.insert(key) {
                return Err("Duplicate meter/identifier target".into());
            }
            if let DataValue::Float(value) = p.value {
                rustman_iot_application::simulation::energy::validate(value, &p.simulation)?;
            } else if p.simulation != SimulationRule::Static {
                return Err("Byte identifiers support Static only".into());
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
            let mut candidate = p.clone();
            candidate.value = value;
            candidate.simulation = SimulationRule::Static;
            self.validate(&[candidate.clone()])?;
            let (key, raw) = point_data(&candidate)?;
            let value = decoded(&candidate, raw.clone())?;
            let mut values = self
                .model
                .values
                .write()
                .map_err(|_| "Meter model lock failed")?;
            *values.get_mut(&key).ok_or("Meter point was removed")? = raw;
            Ok(value)
        })
    }
    fn read<'a>(
        &'a self,
        p: &'a SimulatorDataPoint,
    ) -> TargetFuture<'a, Option<SimulationObservation>> {
        Box::pin(async move {
            let ((meter, di), _) = point_data(p)?;
            let raw = self
                .model
                .value(&meter, di)
                .ok_or("Meter point unavailable")?;
            Ok(Some(decoded(p, raw)?.into()))
        })
    }
}
