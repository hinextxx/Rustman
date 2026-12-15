use iec104::{
    rtu_server::{PointAddress, PointValue},
    types::{
        information_elements::{Diq, Siq},
        quality_descriptors::Qds,
        MDpNa1, MMeNb1, MMeNc1, MSpNa1,
    },
};
use rustman_iot_api::{
    iec104::Iec104StationUpdate, DataValue, ProtocolId, SimulatorPointAccess, SimulatorProfile,
};
use std::{collections::BTreeSet, net::SocketAddr};

pub(super) struct StationModel {
    pub bind: SocketAddr,
    pub points: Vec<StationPoint>,
    pub quality: u8,
    pub allow_controls: bool,
}
pub(super) struct StationPoint {
    pub target: String,
    pub address: PointAddress,
    pub data_type: String,
    pub initial: PointValue,
    pub writable: bool,
}
impl StationModel {
    pub fn validate(profile: &SimulatorProfile) -> Result<Self, String> {
        profile.validate()?;
        if profile.protocol != ProtocolId::Iec104
            || profile.options.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "update_interval_ms" | "quality" | "allow_controls"
                )
            })
        {
            return Err(
                "IEC104 station supports update_interval_ms, quality and allow_controls options only".into(),
            );
        }
        let bind: SocketAddr = profile
            .bind
            .parse()
            .map_err(|_| "Use a loopback IPv4 bind address")?;
        if !bind.is_ipv4() || !bind.ip().is_loopback() {
            return Err("Experimental station is restricted to IPv4 loopback".into());
        }
        if bind.port() == 0 && bind.ip() != std::net::Ipv4Addr::LOCALHOST {
            return Err("Automatic port selection supports 127.0.0.1 only; use a fixed port for another loopback address".into());
        }
        let number = |name: &str| match profile.options.get(name) {
            None => Ok(0),
            Some(DataValue::Unsigned(value)) => Ok(*value),
            _ => Err(format!("{name} must be an unsigned integer")),
        };
        let interval_ms = number("update_interval_ms")?;
        if interval_ms != 0 {
            return Err("Legacy periodic interval is unsupported; configure per-point simulation rules and start them explicitly".into());
        }
        let allow_controls = match profile.options.get("allow_controls") {
            None | Some(DataValue::Boolean(false)) => false,
            Some(DataValue::Boolean(true)) => true,
            _ => return Err("allow_controls must be boolean".into()),
        };
        let quality =
            u8::try_from(number("quality")?).map_err(|_| "Quality must be a byte mask")?;
        let mut addresses = BTreeSet::new();
        let mut points = Vec::new();
        for p in profile.points.iter().filter(|p| {
            p.enabled
                && (p.device_id.is_empty()
                    || profile
                        .devices
                        .iter()
                        .any(|d| d.id == p.device_id && d.enabled))
        }) {
            let (ca, ioa) = p
                .target
                .split_once(':')
                .ok_or("Use CA:IOA, for example 1:100")?;
            let ca: u16 = ca.parse().map_err(|_| "Invalid common address")?;
            let ioa: u32 = ioa.parse().map_err(|_| "Invalid IOA")?;
            if ca == 0
                || ca == u16::MAX
                || !(1..=0xff_ffff).contains(&ioa)
                || !addresses.insert((ca, ioa))
            {
                return Err("Point addresses must be unique; CA 1..65534, IOA 1..16777215".into());
            }
            if (p.access != SimulatorPointAccess::ReadOnly
                && (!allow_controls
                    || !matches!(p.data_type.as_str(), "bool" | "double-point" | "float32")))
                || !p.options.is_empty()
            {
                return Err("Writable points require allow_controls and bool, double-point or float32 type; point options are unsupported".into());
            }
            points.push(StationPoint {
                target: p.target.clone(),
                address: PointAddress::new(ca, ioa),
                data_type: p.data_type.clone(),
                initial: value(&p.data_type, &p.value, quality)?,
                writable: p.access == SimulatorPointAccess::ReadWrite,
            });
        }
        if points.is_empty() || points.len() > rustman_iot_api::iec104::MAX_POINTS {
            return Err("Configure 1..256 enabled station points".into());
        }
        Ok(Self {
            bind,
            points,
            quality,
            allow_controls,
        })
    }
    pub fn update(
        &self,
        update: &Iec104StationUpdate,
    ) -> Result<(PointAddress, PointValue), String> {
        let point = self
            .points
            .iter()
            .find(|p| p.target == update.target)
            .ok_or("Unknown or disabled station point")?;
        Ok((
            point.address,
            value(&point.data_type, &update.value, update.quality)?,
        ))
    }
}

fn value(kind: &str, data: &DataValue, quality: u8) -> Result<PointValue, String> {
    let allowed = if matches!(kind, "bool" | "double-point") {
        0xf0
    } else {
        0xf1
    };
    if quality & !allowed != 0 {
        return Err("Quality contains reserved or unsupported bits for this point type".into());
    }
    match (kind, data) {
        ("bool", DataValue::Boolean(v)) => Ok(PointValue::MSpNa1(MSpNa1 {
            siq: Siq::from_byte(u8::from(*v) | quality),
        })),
        ("double-point", DataValue::Unsigned(v)) if *v <= 3 => Ok(PointValue::MDpNa1(MDpNa1 {
            diq: Diq::from_byte(u8::try_from(*v).expect("validated double point") | quality),
        })),
        ("int16", DataValue::Signed(v)) => Ok(PointValue::MMeNb1(MMeNb1 {
            sva: i16::try_from(*v).map_err(|_| "int16 out of range")?,
            qds: Qds::from_byte(quality),
        })),
        ("float32", DataValue::Float(v)) if v.is_finite() && v.abs() <= f64::from(f32::MAX) => {
            #[allow(clippy::cast_possible_truncation)]
            let value = *v as f32;
            Ok(PointValue::MMeNc1(MMeNc1 {
                value,
                qds: Qds::from_byte(quality),
            }))
        }
        _ => Err(
            "Use bool, double-point (0..3), int16 or finite float32 with matching typed values"
                .into(),
        ),
    }
}
