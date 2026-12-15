//! Local model integration; reuse existing typed memory conversion and scheduling.
use super::{Arc, McMemory, SimulatorDataPoint, McTarget, SlmpPlcProfile, McDataType, encode_bits, encode_words, DataValue};
use rustman_iot_api::simulation::{SimulationCapabilities, SimulationObservation};
use rustman_iot_simulator::simulation::{ApplyFailure, SimulationTarget, TargetFuture};
use std::{collections::HashSet, ops::Range};

pub(super) struct Target {
    pub memory: Arc<McMemory>,
    pub points: Vec<SimulatorDataPoint>,
}

fn resolve(p: &SimulatorDataPoint) -> Result<McTarget, String> {
    McTarget::parse(&p.target, SlmpPlcProfile::QnU, Some(&p.data_type)).map_err(|e| e.to_string())
}

pub(super) fn footprint(p: &SimulatorDataPoint) -> Result<(u16, Range<usize>), String> {
    let t = resolve(p)?;
    let start = usize::try_from(t.device.number()).map_err(|e| e.to_string())?;
    let count = if t.data_type == McDataType::Bool { encode_bits(&p.value).map_err(|e| e.to_string())?.len() }
        else { encode_words(&p.value, t.data_type).map_err(|e| e.to_string())?.len() };
    Ok((t.device.code().as_u16(), start..start.checked_add(count).ok_or("Point range overflow")?))
}

impl SimulationTarget for Target {
    fn capabilities(&self) -> SimulationCapabilities {
        SimulationCapabilities::for_protocol("mitsubishi-mc").expect("qualified MC target")
    }

    fn validate(&self, points: &[SimulatorDataPoint]) -> Result<(), String> {
        let mut occupied = HashSet::new();
        for p in points {
            let (code, range) = footprint(p)?;
            if range.end > self.memory.memory_points { return Err("Point exceeds MC memory".into()); }
            let original = self.points.iter().find(|original| original.enabled && original.id == p.id)
                .ok_or("Unknown MC fixture point")?;
            if footprint(original)? != (code, range.clone()) { return Err("Live values cannot resize or retarget a point".into()); }
            for address in range {
                if !occupied.insert((code, address)) { return Err("Overlapping MC points, including aliases".into()); }
            }
        }
        Ok(())
    }

    fn apply<'a>(&'a self, p: &'a SimulatorDataPoint, value: DataValue) -> TargetFuture<'a, DataValue, ApplyFailure> {
        Box::pin(async move {
            let mut candidate = p.clone();
            candidate.value = value.clone();
            self.validate(&[candidate.clone()])?;
            self.memory.apply_profile_point(&candidate).map_err(|e| e.to_string())?;
            Ok(value)
        })
    }

    fn read<'a>(&'a self, p: &'a SimulatorDataPoint) -> TargetFuture<'a, Option<SimulationObservation>> {
        Box::pin(async move {
            let t = resolve(p)?;
            let (code, range) = footprint(p)?;
            let value = if t.data_type == McDataType::Bool {
                let guard = self.memory.bits.read().map_err(|_| "MC memory lock failed")?;
                DataValue::Boolean(*guard.get(&code).and_then(|v| v.get(range.start)).ok_or("Point outside memory")?)
            } else {
                let guard = self.memory.words.read().map_err(|_| "MC memory lock failed")?;
                let words = guard.get(&code).and_then(|v| v.get(range)).ok_or("Point outside memory")?.to_vec();
                crate::value::decode_words(words, t.data_type, 1).map_err(|e| e.to_string())?
            };
            Ok(Some(value.into()))
        })
    }
}
