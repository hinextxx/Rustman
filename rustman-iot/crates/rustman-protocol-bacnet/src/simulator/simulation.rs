//! Public shared-database integration. No private notification dispatcher is used.
use super::{profile_object, ObjectDatabase, PropertyIdentifier, PropertyValue};
use rustman_iot_api::{DataValue, SimulatorDataPoint, SimulatorPointAccess,
    simulation::{SimulationCapabilities, SimulationObservation, SimulationRule}};
use rustman_iot_simulator::simulation::{ApplyFailure, SimulationTarget, TargetFuture};
use std::{collections::HashSet, sync::Arc};
use tokio::sync::RwLock;

pub(super) struct Target {
    pub database: Arc<RwLock<ObjectDatabase>>,
    pub points: Vec<SimulatorDataPoint>,
}

fn property(p: &SimulatorDataPoint, value: DataValue) -> Result<PropertyValue, String> {
    if p.data_type == "bool" {
        let DataValue::Boolean(value) = value else { return Err("Binary values require bool".into()); };
        Ok(PropertyValue::Enumerated(u32::from(value)))
    } else {
        let kind = if p.data_type == "int32" { "signed" } else { &p.data_type };
        crate::value::to_property_value(value, Some(kind)).map_err(|e| e.to_string())
    }
}

impl SimulationTarget for Target {
    fn capabilities(&self) -> SimulationCapabilities {
        SimulationCapabilities::for_protocol("bacnet").expect("qualified BACnet polling target")
    }

    fn validate(&self, points: &[SimulatorDataPoint]) -> Result<(), String> {
        let mut occupied = HashSet::new();
        for p in points {
            let original = self.points.iter().find(|o| o.id == p.id && o.enabled).ok_or("Unknown BACnet fixture point")?;
            let target = crate::target::parse_target(&p.target).map_err(|e| e.to_string())?;
            if target != crate::target::parse_target(&original.target).map_err(|e| e.to_string())? || p.data_type != original.data_type {
                return Err("Live updates cannot retarget BACnet objects or change type".into());
            }
            if !occupied.insert(target.object_identifier) { return Err("Duplicate BACnet object target".into()); }
            if p.simulation != SimulationRule::Static && p.access != SimulatorPointAccess::ReadWrite {
                return Err("BACnet generation currently requires a writable value object".into());
            }
            profile_object(p).map_err(|e| e.to_string())?;
            property(p, p.value.clone())?;
        }
        Ok(())
    }

    fn apply<'a>(&'a self, p: &'a SimulatorDataPoint, value: DataValue) -> TargetFuture<'a, DataValue, ApplyFailure> {
        Box::pin(async move {
            let target = crate::target::parse_target(&p.target).map_err(|e| e.to_string())?;
            let property = property(p, value.clone())?;
            let mut db = self.database.write().await;
            let object = db.get_mut(&target.object_identifier).ok_or("BACnet object was removed")?;
            // Fixture values occupy the lowest priority, never override higher-priority commands.
            object.write_property(PropertyIdentifier::PRESENT_VALUE, None, property, Some(16)).map_err(|e| e.to_string())?;
            Ok(value)
        })
    }

    fn read<'a>(&'a self, p: &'a SimulatorDataPoint) -> TargetFuture<'a, Option<SimulationObservation>> {
        Box::pin(async move {
            let target = crate::target::parse_target(&p.target).map_err(|e| e.to_string())?;
            let db = self.database.read().await;
            let object = db.get(&target.object_identifier).ok_or("BACnet object was removed")?;
            let value = object.read_property(PropertyIdentifier::PRESENT_VALUE, None).map_err(|e| e.to_string())?;
            let value = match (p.data_type.as_str(), value) {
                ("bool", PropertyValue::Enumerated(value @ 0..=1)) => DataValue::Boolean(value == 1),
                (_, value) => crate::value::from_property_value(value),
            };
            Ok(Some(value.into()))
        })
    }
}
