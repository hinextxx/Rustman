//! Editable transport drafts; validation happens only when opening the active transport.
use std::collections::BTreeMap;

use rustman_iot_api::SerialSettings;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ModbusTransport {
    #[default]
    Tcp,
    Rtu,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModbusTransportDraft {
    pub transport: ModbusTransport,
    pub device: String,
    pub baud_rate: String,
    pub parity: String,
    pub stop_bits: String,
    pub virtual_port: bool,
}

impl ModbusTransportDraft {
    pub fn from_settings(settings: &BTreeMap<String, String>) -> Self {
        let value =
            |key: &str, default: &str| settings.get(key).cloned().unwrap_or_else(|| default.into());
        Self {
            transport: if value("transport", "TCP") == "RTU" {
                ModbusTransport::Rtu
            } else {
                ModbusTransport::Tcp
            },
            device: value("device", ""),
            baud_rate: value("baud_rate", "9600"),
            parity: value("parity", "Even"),
            stop_bits: value("stop_bits", "1"),
            virtual_port: value("virtual_port", "false") == "true",
        }
    }

    pub fn settings(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            (
                "transport".into(),
                if self.transport == ModbusTransport::Rtu {
                    "RTU"
                } else {
                    "TCP"
                }
                .into(),
            ),
            ("device".into(), self.device.clone()),
            ("baud_rate".into(), self.baud_rate.clone()),
            ("parity".into(), self.parity.clone()),
            ("stop_bits".into(), self.stop_bits.clone()),
            ("virtual_port".into(), self.virtual_port.to_string()),
        ])
    }

    pub fn serial_settings(&self) -> Result<Option<SerialSettings>, String> {
        if self.transport == ModbusTransport::Tcp {
            return Ok(None);
        }
        SerialSettings::from_options(&self.settings()).map(Some)
    }
}

pub(crate) fn transport_edit_locked(operation_pending: bool, endpoint_active: bool) -> bool {
    operation_pending || endpoint_active
}
