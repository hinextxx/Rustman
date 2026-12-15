use async_trait::async_trait;
use rust7::{S7Client, S7Error, S7_WL_BYTE};
use rustman_iot_api::{
    ConnectionOptions, DataValue, DiagnosticDirection, DiagnosticEvent, OperationKind,
    OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};

use crate::target::{S7DataType, S7Target};
use crate::value::{decode_values, encode_values};

const DEFAULT_RACK: u16 = 0;
const DEFAULT_SLOT: u16 = 2;
const DEFAULT_CONNECTION_TYPE: u16 = 1;

pub struct SiemensS7Connector;

pub struct SiemensS7Client {
    client: Option<S7Client>,
    endpoint: String,
}

#[async_trait]
impl ProtocolConnector for SiemensS7Connector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::SiemensS7
    }

    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        if options.endpoint.host.trim().is_empty() {
            return Err(RuntimeError::Connection(
                "Siemens S7 endpoint host cannot be empty".into(),
            ));
        }
        let rack = endpoint_u16_option(&options, "rack", DEFAULT_RACK)?;
        let slot = endpoint_u16_option(&options, "slot", DEFAULT_SLOT)?;
        let connection_type =
            endpoint_u16_option(&options, "connection_type", DEFAULT_CONNECTION_TYPE)?;
        let host = options.endpoint.host.clone();
        let port = options.endpoint.port;
        let timeout_ms = u64::try_from(options.timeout.as_millis()).unwrap_or(u64::MAX);
        if timeout_ms == 0 {
            return Err(RuntimeError::Connection(
                "Siemens S7 timeout must be greater than zero".into(),
            ));
        }
        let client = tokio::task::spawn_blocking(move || {
            let mut client = S7Client::new();
            client.set_connection_port(port)?;
            client.set_connection_type(connection_type)?;
            client.set_timeout(timeout_ms, timeout_ms, timeout_ms)?;
            client.connect_rack_slot(&host, rack, slot)?;
            Ok::<_, S7Error>(client)
        })
        .await
        .map_err(|error| RuntimeError::Connection(error.to_string()))?
        .map_err(|error| map_connection_error(&error))?;

        Ok(Box::new(SiemensS7Client {
            client: Some(client),
            endpoint: options.endpoint.authority(),
        }))
    }
}

#[async_trait]
impl ProtocolSession for SiemensS7Client {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::SiemensS7
    }

    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        let data_type = text_option(&request, "data_type")?;
        let target = S7Target::parse(&request.target)?.with_data_type(data_type.as_deref())?;
        let operation = match request.operation {
            OperationKind::Read => "ReadVar",
            OperationKind::Write => "WriteVar",
            operation => {
                return Err(RuntimeError::Operation(format!(
                    "Siemens S7 operation {operation:?} is not implemented yet"
                )))
            }
        };
        let value = match request.operation {
            OperationKind::Read => self.read(target, request.quantity).await?,
            OperationKind::Write => self.write(target, request.value).await?,
            _ => unreachable!("unsupported operations return before dispatch"),
        };
        Ok(OperationResponse {
            value,
            diagnostics: request_diagnostics(&self.endpoint, operation, &request.target),
        })
    }

    async fn disconnect(&mut self) -> Result<()> {
        let Some(mut client) = self.client.take() else {
            return Ok(());
        };
        tokio::task::spawn_blocking(move || client.disconnect())
            .await
            .map_err(|error| RuntimeError::Connection(error.to_string()))?;
        Ok(())
    }
}

impl SiemensS7Client {
    async fn read(&mut self, target: S7Target, quantity: Option<u32>) -> Result<DataValue> {
        let quantity = usize::try_from(quantity.unwrap_or(1))
            .map_err(|_| RuntimeError::Operation("Siemens S7 read quantity is too large".into()))?;
        if quantity == 0 {
            return Err(RuntimeError::Operation(
                "Siemens S7 read quantity must be greater than zero".into(),
            ));
        }
        if target.data_type == S7DataType::Bool {
            return self.read_bits(target, quantity).await;
        }
        let size = target
            .data_type
            .width()
            .checked_mul(quantity)
            .ok_or_else(|| RuntimeError::Operation("Siemens S7 read is too large".into()))?;
        if size > usize::from(u16::MAX) {
            return Err(RuntimeError::Operation(
                "Siemens S7 read cannot exceed 65535 bytes".into(),
            ));
        }
        let start = checked_u16_offset(target.byte_offset)?;
        let area = target.area.code();
        let db = target.db_number;
        let bytes = self
            .with_client(move |client| {
                let mut data = vec![0_u8; size];
                client.read_area(area, db, start, S7_WL_BYTE, &mut data)?;
                Ok(data)
            })
            .await?;
        decode_values(&bytes, target.data_type, quantity)
    }

    async fn read_bits(&mut self, target: S7Target, quantity: usize) -> Result<DataValue> {
        let first_bit = usize::from(target.bit_offset);
        let byte_count = first_bit
            .checked_add(quantity)
            .and_then(|bits| bits.checked_add(7))
            .map(|bits| bits / 8)
            .ok_or_else(|| RuntimeError::Operation("Siemens S7 bit read is too large".into()))?;
        if byte_count > usize::from(u16::MAX) {
            return Err(RuntimeError::Operation(
                "Siemens S7 bit read cannot exceed 65535 bytes".into(),
            ));
        }
        let start = checked_u16_offset(target.byte_offset)?;
        let area = target.area.code();
        let db = target.db_number;
        let bytes = self
            .with_client(move |client| {
                let mut data = vec![0_u8; byte_count];
                client.read_area(area, db, start, S7_WL_BYTE, &mut data)?;
                Ok(data)
            })
            .await?;
        let values = (0..quantity)
            .map(|index| {
                let bit = first_bit + index;
                DataValue::Boolean(bytes[bit / 8] & (1 << (bit % 8)) != 0)
            })
            .collect::<Vec<_>>();
        if quantity == 1 {
            Ok(values.into_iter().next().expect("one bit value"))
        } else {
            Ok(DataValue::List(values))
        }
    }

    async fn write(&mut self, target: S7Target, value: Option<DataValue>) -> Result<DataValue> {
        let value = value
            .ok_or_else(|| RuntimeError::Operation("Siemens S7 write requires a value".into()))?;
        let start = checked_u16_offset(target.byte_offset)?;
        let area = target.area.code();
        let db = target.db_number;
        if target.data_type == S7DataType::Bool {
            let DataValue::Boolean(bit_value) = value else {
                return Err(RuntimeError::Operation(
                    "Siemens S7 bool writes require a boolean value".into(),
                ));
            };
            let bit = target.bit_offset;
            self.with_client(move |client| {
                client.write_bit(area, db, start, bit, bit_value)?;
                Ok(())
            })
            .await?;
            return Ok(DataValue::Boolean(bit_value));
        }
        let encoded = encode_values(value.clone(), target.data_type)?;
        if encoded.is_empty() {
            return Err(RuntimeError::Operation(
                "Siemens S7 writes require at least one byte".into(),
            ));
        }
        self.with_client(move |client| {
            client.write_area(area, db, start, S7_WL_BYTE, &encoded)?;
            Ok(())
        })
        .await?;
        Ok(value)
    }

    async fn with_client<T, F>(&mut self, operation: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut S7Client) -> std::result::Result<T, S7Error> + Send + 'static,
    {
        let mut client = self
            .client
            .take()
            .ok_or_else(|| RuntimeError::Connection("Siemens S7 session is disconnected".into()))?;
        let joined = tokio::task::spawn_blocking(move || {
            let result = operation(&mut client);
            (client, result)
        })
        .await
        .map_err(|error| RuntimeError::Operation(error.to_string()))?;
        self.client = Some(joined.0);
        joined.1.map_err(|error| map_operation_error(&error))
    }
}

fn checked_u16_offset(offset: u32) -> Result<u16> {
    u16::try_from(offset)
        .map_err(|_| RuntimeError::Operation("Siemens S7 byte offset must be below 65536".into()))
}

fn endpoint_u16_option(options: &ConnectionOptions, key: &str, default: u16) -> Result<u16> {
    options
        .endpoint
        .options
        .get(key)
        .map_or(Ok(default), |value| {
            value.parse::<u16>().map_err(|error| {
                RuntimeError::Connection(format!(
                    "Siemens S7 {key} must be an unsigned 16-bit integer: {error}"
                ))
            })
        })
}

fn text_option(request: &OperationRequest, key: &str) -> Result<Option<String>> {
    match request.options.get(key) {
        None => Ok(None),
        Some(DataValue::Text(value)) => Ok(Some(value.clone())),
        Some(_) => Err(RuntimeError::Operation(format!(
            "Siemens S7 option '{key}' must be text"
        ))),
    }
}

fn map_connection_error(error: &S7Error) -> RuntimeError {
    if is_timeout(error) {
        RuntimeError::Timeout
    } else {
        RuntimeError::Connection(error.to_string())
    }
}

fn map_operation_error(error: &S7Error) -> RuntimeError {
    if is_timeout(error) {
        RuntimeError::Timeout
    } else {
        RuntimeError::Operation(error.to_string())
    }
}

fn is_timeout(error: &S7Error) -> bool {
    matches!(
        error,
        S7Error::Io(source)
            if matches!(
                source.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            )
    )
}

fn request_diagnostics(endpoint: &str, operation: &str, target: &str) -> Vec<DiagnosticEvent> {
    vec![
        DiagnosticEvent {
            direction: DiagnosticDirection::Request,
            summary: format!("{operation} {target} via {endpoint}"),
            raw: Vec::new(),
        },
        DiagnosticEvent {
            direction: DiagnosticDirection::Response,
            summary: format!("{operation} response received"),
            raw: Vec::new(),
        },
    ]
}
