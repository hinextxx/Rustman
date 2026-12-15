//! Local model integration. Wire encoding and scheduling stay in their existing layers.
use super::{Arc, FinsMemory, SimulatorDataPoint, FinsTarget, FinsWordOrder, DataValue, FinsMemoryArea, FinsDataType, encode_values};
use rustman_iot_api::simulation::{SimulationCapabilities, SimulationObservation};
use rustman_iot_simulator::simulation::{ApplyFailure, SimulationTarget, TargetFuture};
use std::{collections::HashSet, ops::Range};

pub(super) struct Target {
    pub memory: Arc<FinsMemory>,
    pub points: Vec<SimulatorDataPoint>,
}

fn resolve(p: &SimulatorDataPoint) -> Result<FinsTarget, String> {
    FinsTarget::parse(&p.target).and_then(|t| t.with_data_type(Some(&p.data_type))).map_err(|e| e.to_string())
}

fn order(p: &SimulatorDataPoint) -> Result<FinsWordOrder, String> {
    match p.options.get("word_order") {
        None => Ok(FinsWordOrder::Abcd),
        Some(DataValue::Text(value)) => FinsWordOrder::parse(value).map_err(|e| e.to_string()),
        _ => Err("word_order must be text".into()),
    }
}

pub(super) fn footprint(p: &SimulatorDataPoint) -> Result<(FinsMemoryArea, Range<usize>), String> {
    let t = resolve(p)?;
    let (start, count) = if t.data_type == FinsDataType::Bool {
        if !matches!(p.value, DataValue::Boolean(_)) { return Err("Bit points require bool".into()); }
        (usize::from(t.word_address) * 16 + usize::from(t.bit_offset.unwrap_or(0)), 1)
    } else {
        let bytes = encode_values(p.value.clone(), t.data_type, order(p)?).map_err(|e| e.to_string())?;
        (usize::from(t.word_address) * 16, bytes.len() * 8)
    };
    Ok((t.area, start..start.checked_add(count).ok_or("Point range overflow")?))
}

impl SimulationTarget for Target {
    fn capabilities(&self) -> SimulationCapabilities {
        SimulationCapabilities::for_protocol("omron-fins").expect("qualified FINS target")
    }

    fn validate(&self, points: &[SimulatorDataPoint]) -> Result<(), String> {
        let mut occupied = HashSet::new();
        for p in points {
            let (area, bits) = footprint(p)?;
            if bits.end > self.memory.memory_words * 16 { return Err("Point exceeds FINS memory".into()); }
            let original = self.points.iter().find(|original| original.enabled && original.id == p.id)
                .ok_or("Unknown FINS fixture point")?;
            if footprint(original)? != (area, bits.clone()) { return Err("Live values cannot resize or retarget a point".into()); }
            for bit in bits {
                if !occupied.insert((area, bit)) { return Err("Overlapping FINS points, including bit/word aliases".into()); }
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
            let (_, bits) = footprint(p)?;
            let guard = self.memory.words.read().map_err(|_| "FINS memory lock failed")?;
            let words = guard.get(&t.area).ok_or("Missing FINS area")?;
            let value = if let Some(bit) = t.bit_offset {
                DataValue::Boolean(words.get(usize::from(t.word_address)).ok_or("Point outside memory")? & (1 << bit) != 0)
            } else {
                let data = words.get(bits.start / 16..bits.end / 16).ok_or("Point outside memory")?
                    .iter().flat_map(|word| word.to_be_bytes()).collect::<Vec<_>>();
                crate::value::decode_values(&data, t.data_type, 1, order(p)?).map_err(|e| e.to_string())?
            };
            Ok(Some(value.into()))
        })
    }
}
