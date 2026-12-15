use async_snmp::{Value, VarBind};
use rustman_iot_api::{
    snmp::{SnmpBinding, SnmpValueKind as Kind},
    DataValue,
};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn binding(binding: VarBind, received_unix_ms: u64) -> Result<SnmpBinding, String> {
    let (kind, value) = match binding.value {
        Value::Integer(v) => (Kind::Integer, DataValue::Signed(i64::from(v))),
        Value::OctetString(v) => (Kind::OctetString, DataValue::Bytes(v.to_vec())),
        Value::Null => (Kind::Null, DataValue::Null),
        Value::ObjectIdentifier(v) => (Kind::ObjectIdentifier, DataValue::Text(v.to_string())),
        Value::IpAddress(v) => (
            Kind::IpAddress,
            DataValue::Text(std::net::Ipv4Addr::from(v).to_string()),
        ),
        Value::Counter32(v) => (Kind::Counter32, DataValue::Unsigned(u64::from(v))),
        Value::Gauge32(v) => (Kind::Gauge32, DataValue::Unsigned(u64::from(v))),
        Value::UInteger32(v) => (Kind::UInteger32, DataValue::Unsigned(u64::from(v))),
        Value::TimeTicks(v) => (Kind::TimeTicks, DataValue::Unsigned(u64::from(v))),
        Value::Opaque(v) => (Kind::Opaque, DataValue::Bytes(v.to_vec())),
        Value::Nsap(v) => (Kind::Nsap, DataValue::Bytes(v.to_vec())),
        Value::Counter64(v) => (Kind::Counter64, DataValue::Unsigned(v)),
        Value::NoSuchObject => (Kind::NoSuchObject, DataValue::Null),
        Value::NoSuchInstance => (Kind::NoSuchInstance, DataValue::Null),
        Value::EndOfMibView => (Kind::EndOfMibView, DataValue::Null),
        Value::Unknown { tag, data } => (Kind::Unknown { tag }, DataValue::Bytes(data.to_vec())),
        _ => return Err("Unsupported upstream SNMP value kind".into()),
    };
    Ok(SnmpBinding {
        oid: binding.oid.to_string(),
        kind,
        value,
        received_unix_ms,
    })
}

pub(super) fn receipt_ms() -> Result<u64, String> {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "Local receipt clock is before the epoch")?
            .as_millis(),
    )
    .map_err(|_| "Local receipt clock is out of range".into())
}
