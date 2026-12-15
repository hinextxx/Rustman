//! Exact SNMP authoring values shared by independent agent and notification workflows.
use rustman_iot_api::snmp::service::SnmpAgentValue as Value;

pub const VALUE_KINDS: [&str; 8] = [
    "Integer",
    "OctetString",
    "ObjectIdentifier",
    "IpAddress",
    "Counter32",
    "Gauge32",
    "TimeTicks",
    "Counter64",
];

pub fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Integer(_) => "Integer",
        Value::OctetString(_) => "OctetString",
        Value::ObjectIdentifier(_) => "ObjectIdentifier",
        Value::IpAddress(_) => "IpAddress",
        Value::Counter32(_) => "Counter32",
        Value::Gauge32(_) => "Gauge32",
        Value::TimeTicks(_) => "TimeTicks",
        Value::Counter64(_) => "Counter64",
    }
}

pub fn value_text(value: &Value) -> String {
    match value {
        Value::Integer(v) => v.to_string(),
        Value::OctetString(v) => serde_json::to_string(v).unwrap_or_default(),
        Value::ObjectIdentifier(v) => v.clone(),
        Value::IpAddress(v) => v.to_string(),
        Value::Counter32(v) | Value::Gauge32(v) | Value::TimeTicks(v) => v.to_string(),
        Value::Counter64(v) => v.to_string(),
    }
}

/// # Errors
/// Rejects invalid typed values; octets use a JSON byte array, not lossy text.
pub fn parse_value(kind: &str, text: &str) -> Result<Value, String> {
    if text.len() > 8192 {
        return Err("SNMP value input exceeds 8 KiB".into());
    }
    let text = text.trim();
    let value = match kind {
        "Integer" => Value::Integer(text.parse().map_err(|_| "Use a signed 32-bit integer")?),
        "Counter32" => {
            Value::Counter32(text.parse().map_err(|_| "Use an unsigned 32-bit integer")?)
        }
        "Gauge32" => Value::Gauge32(text.parse().map_err(|_| "Use an unsigned 32-bit integer")?),
        "TimeTicks" => Value::TimeTicks(
            text.parse()
                .map_err(|_| "Use unsigned 32-bit hundredths of a second")?,
        ),
        "Counter64" => {
            Value::Counter64(text.parse().map_err(|_| "Use an unsigned 64-bit integer")?)
        }
        "IpAddress" => Value::IpAddress(text.parse().map_err(|_| "Use an IPv4 address")?),
        "ObjectIdentifier" => Value::ObjectIdentifier(text.into()),
        "OctetString" => Value::OctetString(
            serde_json::from_str(text)
                .map_err(|_| "Use a JSON array of bytes, for example [0,255]")?,
        ),
        _ => return Err("Unsupported SNMP agent value kind".into()),
    };
    value.validate()?;
    Ok(value)
}

/// # Errors
/// Rejects unsupported kinds; changing type explicitly resets the draft value.
pub fn default_value(kind: &str) -> Result<Value, String> {
    parse_value(
        kind,
        match kind {
            "OctetString" => "[]",
            "ObjectIdentifier" => "1.3.6.1",
            "IpAddress" => "0.0.0.0",
            _ => "0",
        },
    )
}
