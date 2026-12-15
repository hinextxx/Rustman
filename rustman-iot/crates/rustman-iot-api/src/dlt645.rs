//! Read-only DL/T 645-2007 contracts; no transport or codec dependencies.
use crate::{
    ConnectionOptions, DataValue, Endpoint, OperationKind, OperationRequest, SerialSettings,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};
mod identifiers;
pub use identifiers::{numeric_identifier, NumericIdentifier, NUMERIC_IDENTIFIERS};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Dlt645Transport {
    Tcp { host: String, port: u16 },
    Serial { settings: SerialSettings },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dlt645Connection {
    pub transport: Dlt645Transport,
    pub timeout_ms: u64,
}

impl Dlt645Connection {
    /// # Errors
    /// Rejects invalid endpoints and unbounded operation deadlines.
    pub fn validate(&self) -> Result<(), String> {
        if !(100..=30_000).contains(&self.timeout_ms) {
            return Err("Timeout must be 100..30000 ms".into());
        }
        match &self.transport {
            Dlt645Transport::Tcp { host, port } => {
                if host.trim().is_empty() || host.len() > 253 || host.contains('\0') || *port == 0 {
                    return Err("A TCP host and port 1..65535 are required".into());
                }
            }
            Dlt645Transport::Serial { settings } => {
                SerialSettings::from_options(&settings.options())?;
            }
        }
        Ok(())
    }

    /// # Errors
    /// Rejects invalid configuration or serialization failure.
    pub fn options(&self) -> Result<ConnectionOptions, String> {
        self.validate()?;
        let mut endpoint = Endpoint::new("dlt645", 0);
        endpoint.options.insert(
            "dlt645".into(),
            serde_json::to_string(self).map_err(|e| e.to_string())?,
        );
        Ok(ConnectionOptions::new(
            endpoint,
            Duration::from_millis(self.timeout_ms),
        ))
    }

    /// # Errors
    /// Rejects missing, ambiguous or inconsistent connection options.
    pub fn from_options(options: &ConnectionOptions) -> Result<Self, String> {
        if options.endpoint.options.len() != 1 {
            return Err("Only typed DL/T 645 configuration is supported".into());
        }
        let config: Self = serde_json::from_str(
            options
                .endpoint
                .options
                .get("dlt645")
                .ok_or("Missing DL/T 645 configuration")?,
        )
        .map_err(|e| e.to_string())?;
        config.validate()?;
        if options.timeout != Duration::from_millis(config.timeout_ms) {
            return Err("Conflicting DL/T 645 timeouts".into());
        }
        Ok(config)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dlt645Read {
    pub meter: String,
    pub identifier: u32,
}

impl Dlt645Read {
    /// # Errors
    /// Only an explicit 12-digit decimal meter address is admitted.
    pub fn validate(&self) -> Result<(), String> {
        if self.meter.len() != 12
            || !self.meter.bytes().all(|b| b.is_ascii_digit())
            || self.meter == "999999999999"
        {
            return Err(
                "Use an explicit 12-digit decimal meter address; no broadcast or wildcard".into(),
            );
        }
        Ok(())
    }

    /// # Errors
    /// Rejects invalid addresses before constructing a read-only operation.
    pub fn request(&self) -> Result<OperationRequest, String> {
        self.validate()?;
        Ok(OperationRequest {
            operation: OperationKind::Read,
            target: format!("{}:{:08X}", self.meter, self.identifier),
            quantity: None,
            value: None,
            options: BTreeMap::new(),
        })
    }

    /// # Errors
    /// Rejects non-read operations, extra fields and malformed identifiers.
    pub fn from_request(request: &OperationRequest) -> Result<Self, String> {
        if request.operation != OperationKind::Read
            || request.value.is_some()
            || request.quantity.is_some()
            || !request.options.is_empty()
        {
            return Err("Only single-identifier reads are supported".into());
        }
        let (meter, identifier) = request
            .target
            .split_once(':')
            .ok_or("Use meter:identifier")?;
        if identifier.len() != 8 || !identifier.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Identifier must contain exactly eight hexadecimal digits".into());
        }
        let result = Self {
            meter: meter.into(),
            identifier: u32::from_str_radix(identifier, 16).map_err(|e| e.to_string())?,
        };
        result.validate()?;
        Ok(result)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dlt645Reading {
    pub meter: String,
    pub identifier: u32,
    pub raw: Vec<u8>,
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub received_unix_ms: u64,
}

impl Dlt645Reading {
    /// # Errors
    /// Rejects malformed backend response values.
    pub fn from_value(value: &DataValue) -> Result<Self, String> {
        let DataValue::Text(json) = value else {
            return Err("Invalid DL/T 645 reading".into());
        };
        serde_json::from_str(json).map_err(|e| e.to_string())
    }
}
