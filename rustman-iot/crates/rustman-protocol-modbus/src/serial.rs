use async_trait::async_trait;
use rustman_iot_api::{ConnectionOptions, ProtocolId, SerialParity, SerialSettings};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};
use tokio_serial::SerialStream;

use crate::ModbusClient;

pub struct ModbusRtuConnector;

pub(crate) fn open(settings: &SerialSettings) -> Result<SerialStream> {
    SerialSettings::from_options(&settings.options()).map_err(RuntimeError::Connection)?;
    rustman_serial::open(&rustman_serial::SerialConfig {
        device: settings.device.clone(),
        baud_rate: settings.baud_rate,
        parity: match settings.parity {
            SerialParity::None => rustman_serial::Parity::None,
            SerialParity::Even => rustman_serial::Parity::Even,
            SerialParity::Odd => rustman_serial::Parity::Odd,
        },
        stop_bits: settings.stop_bits,
        virtual_port: settings.virtual_port,
        ..Default::default()
    })
    .map_err(RuntimeError::Connection)
}

#[async_trait]
impl ProtocolConnector for ModbusRtuConnector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::ModbusRtu
    }

    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        let settings = SerialSettings::from_options(&options.endpoint.options)
            .map_err(RuntimeError::Connection)?;
        let unit = options
            .endpoint
            .options
            .get("unit_id")
            .map_or("1", String::as_str)
            .parse::<u8>()
            .ok()
            .filter(|unit| (1..=247).contains(unit))
            .ok_or_else(|| {
                RuntimeError::Connection(
                    "RTU unit ID must be between 1 and 247; broadcast is not supported".into(),
                )
            })?;
        if options.timeout.is_zero() || options.timeout > std::time::Duration::from_mins(2) {
            return Err(RuntimeError::Connection(
                "RTU timeout must be positive and at most 120 seconds".into(),
            ));
        }
        Ok(Box::new(ModbusClient::attach_rtu(
            open(&settings)?,
            unit,
            options.timeout,
        )))
    }
}
