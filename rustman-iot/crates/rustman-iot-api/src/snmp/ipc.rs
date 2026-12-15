use super::{SnmpCommand, SnmpConnection, SnmpReply, MAX_PAGES, MAX_REPLY_BYTES, MAX_ROWS};
use crate::{ConnectionOptions, DataValue, Endpoint, OperationKind, OperationRequest};
use std::{collections::BTreeMap, time::Duration};

impl SnmpConnection {
    /// # Errors
    /// Rejects invalid configuration before encoding the daemon command.
    pub fn options(&self) -> Result<ConnectionOptions, String> {
        self.validate()?;
        let mut endpoint = Endpoint::new(self.host.clone(), self.port);
        endpoint.options.insert(
            "snmp_v2c".into(),
            serde_json::to_string(self).map_err(|_| "Invalid SNMP configuration")?,
        );
        Ok(ConnectionOptions::new(
            endpoint,
            Duration::from_millis(self.timeout_ms),
        ))
    }

    /// # Errors
    /// Rejects ambiguous, oversized, unqualified-security or inconsistent options.
    pub fn from_options(options: &ConnectionOptions) -> Result<Self, String> {
        let text = options
            .endpoint
            .options
            .get("snmp_v2c")
            .ok_or("Typed SNMP v2c configuration required")?;
        if options.endpoint.options.len() != 1 || text.len() > 4096 {
            return Err("Unsupported or oversized SNMP configuration".into());
        }
        let config: Self =
            serde_json::from_str(text).map_err(|_| "Invalid typed SNMP v2c configuration")?;
        config.validate()?;
        if options.endpoint.host != config.host
            || options.endpoint.port != config.port
            || options.timeout != Duration::from_millis(config.timeout_ms)
        {
            return Err("Conflicting SNMP endpoint or timeout".into());
        }
        Ok(config)
    }
}

impl SnmpCommand {
    /// # Errors
    /// Rejects invalid read limits before daemon dispatch.
    pub fn request(&self) -> Result<OperationRequest, String> {
        self.validate()?;
        Ok(OperationRequest {
            operation: OperationKind::Read,
            target: "snmp-workspace".into(),
            quantity: None,
            value: None,
            options: BTreeMap::from([(
                "snmp_command".into(),
                DataValue::Text(
                    serde_json::to_string(self).map_err(|_| "Invalid SNMP read definition")?,
                ),
            )]),
        })
    }

    /// # Errors
    /// Rejects writes, unknown commands and ambiguous or oversized envelopes.
    pub fn from_request(request: &OperationRequest) -> Result<Self, String> {
        if request.operation != OperationKind::Read
            || request.target != "snmp-workspace"
            || request.quantity.is_some()
            || request.value.is_some()
            || request.options.len() != 1
        {
            return Err("Only typed read-only SNMP commands are supported".into());
        }
        let Some(DataValue::Text(text)) = request.options.get("snmp_command") else {
            return Err("Missing typed SNMP read command".into());
        };
        if text.len() > 24 * 1024 {
            return Err("Oversized SNMP read command".into());
        }
        let command: Self =
            serde_json::from_str(text).map_err(|_| "Invalid typed SNMP read command")?;
        command.validate()?;
        Ok(command)
    }
}

impl SnmpReply {
    /// # Errors
    /// Rejects observations outside the admitted daemon response budget.
    pub fn value(&self) -> Result<DataValue, String> {
        self.validate()?;
        let text = serde_json::to_string(self).map_err(|_| "Invalid SNMP observation")?;
        if text.len() > MAX_REPLY_BYTES {
            return Err("SNMP observation exceeds 256 KiB".into());
        }
        Ok(DataValue::Text(text))
    }

    /// # Errors
    /// Rejects unbounded, malformed or unexpected daemon replies.
    pub fn decode(value: &DataValue) -> Result<Self, String> {
        let DataValue::Text(text) = value else {
            return Err("Invalid SNMP reply envelope".into());
        };
        if text.len() > MAX_REPLY_BYTES {
            return Err("SNMP observation exceeds 256 KiB".into());
        }
        let reply: Self = serde_json::from_str(text).map_err(|_| "Invalid SNMP observation")?;
        reply.validate()?;
        Ok(reply)
    }

    fn validate(&self) -> Result<(), String> {
        if self.bindings.len() > usize::from(MAX_ROWS)
            || self.pages > MAX_PAGES
            || self.message.len() > 512
            || self.bindings.iter().any(|row| row.oid.len() > 1024)
        {
            return Err("SNMP reply exceeds admitted observation limits".into());
        }
        Ok(())
    }
}
