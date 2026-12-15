use rustman_iot_api::{
    dlt645::Dlt645Read, DataValue, ProtocolId, SerialSettings, SimulatorPointAccess,
    SimulatorProfile,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::RwLock,
};

pub(super) struct Model {
    pub(super) values: RwLock<BTreeMap<(String, u32), Vec<u8>>>,
    meters: BTreeSet<String>,
    pub serial: Option<SerialSettings>,
    pub delay_ms: u64,
}
impl Model {
    pub(super) fn new(profile: &SimulatorProfile) -> Result<Self, String> {
        profile.validate()?;
        if profile.protocol != ProtocolId::Dlt645 || profile.points.len() > 256 {
            return Err("Use a DL/T 645 profile with at most 256 points".into());
        }
        for key in profile.options.keys() {
            if !matches!(
                key.as_str(),
                "serial_settings" | "response_delay_ms" | "update_interval_ms"
            ) {
                return Err(format!("Unsupported DL/T 645 service option: {key}"));
            }
        }
        let serial = match profile.options.get("serial_settings") {
            None => None,
            Some(DataValue::Text(json)) => {
                let settings: SerialSettings =
                    serde_json::from_str(json).map_err(|e| e.to_string())?;
                SerialSettings::from_options(&settings.options())?;
                Some(settings)
            }
            _ => return Err("serial_settings must be a typed settings document".into()),
        };
        let number = |key: &str| match profile.options.get(key) {
            None => Ok(0),
            Some(DataValue::Unsigned(n)) => Ok(*n),
            _ => Err(format!("{key} must be unsigned")),
        };
        let delay_ms = number("response_delay_ms")?;
        let interval_ms = number("update_interval_ms")?;
        if interval_ms != 0 {
            return Err(
                "Legacy update_interval_ms is disabled; configure per-point Ramp up with Hold"
                    .into(),
            );
        }
        if delay_ms > 10_000 {
            return Err("Delay must be 0..10000 ms".into());
        }
        let mut values = BTreeMap::new();
        let mut meters = BTreeSet::new();
        for point in profile.points.iter().filter(|p| p.enabled) {
            let ((meter, identifier), raw) = point_data(point)?;
            if values.insert((meter.clone(), identifier), raw).is_some() {
                return Err("Duplicate meter/identifier target".into());
            }
            meters.insert(meter);
        }
        if values.is_empty() || meters.len() > 32 {
            return Err("Configure 1..32 meters with enabled data points".into());
        }
        Ok(Self {
            values: RwLock::new(values),
            meters,
            serial,
            delay_ms,
        })
    }
    pub(super) fn has_meter(&self, meter: &str) -> bool {
        self.meters.contains(meter)
    }
    pub(super) fn value(&self, meter: &str, di: u32) -> Option<Vec<u8>> {
        self.values.read().ok()?.get(&(meter.into(), di)).cloned()
    }
}

pub(super) fn point_data(
    point: &rustman_iot_api::SimulatorDataPoint,
) -> Result<((String, u32), Vec<u8>), String> {
    if point.access != SimulatorPointAccess::ReadOnly {
        return Err("DL/T 645 meter points must be Read Only".into());
    }
    let (meter, di) = point
        .target
        .split_once(':')
        .ok_or("Use meter:identifier targets")?;
    if di.len() != 8 || !di.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Use eight hexadecimal identifier digits".into());
    }
    let identifier = u32::from_str_radix(di, 16).map_err(|e| e.to_string())?;
    Dlt645Read {
        meter: meter.into(),
        identifier,
    }
    .validate()?;
    let raw = match (&point.value, point.data_type.as_str()) {
        (DataValue::Float(value), "float64") if matches!(identifier, 0x0001_0000 | 0x0002_0000) => {
            encode_energy(*value)?
        }
        (DataValue::Bytes(bytes), "bytes") if !bytes.is_empty() && bytes.len() <= 64 => {
            bytes.clone()
        }
        _ => {
            return Err(
                "Use float64 kWh for 00010000/00020000, or bytes (1..64 decoded data bytes)".into(),
            )
        }
    };
    if matches!(identifier, 0x0001_0000 | 0x0002_0000) {
        if raw.len() != 4 {
            return Err("Energy requires four BCD bytes".into());
        }
        proto_common::bcd::decode(&raw).map_err(|e| e.to_string())?;
    }
    Ok(((meter.into(), identifier), raw))
}

fn encode_energy(value: f64) -> Result<Vec<u8>, String> {
    let scaled = rustman_iot_application::simulation::energy::centi_kwh(value)?;
    proto_common::bcd::encode(scaled, 4).ok_or_else(|| "Energy exceeds the four-byte format".into())
}
