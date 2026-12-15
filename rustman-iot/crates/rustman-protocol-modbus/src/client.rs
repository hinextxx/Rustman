use std::net::SocketAddr;
use std::time::Duration;

use async_trait::async_trait;
use rustman_iot_api::{
    ConnectionOptions, DataValue, OperationKind, OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{
    ProtocolConnector, ProtocolSession, Result as RuntimeResult, RuntimeError,
};
use tokio_modbus::client::Client;
use tokio_modbus::{Request, Response, Slave};
use tokio_modbus::prelude::SlaveContext;

use crate::diagnostics::{DiagnosticCapture, RecordingStream};

pub struct ModbusTcpConnector;

pub struct ModbusClient {
    context: Option<tokio_modbus::client::Context>,
    protocol: ProtocolId,
    timeout: Duration,
    default_unit: u8,
    diagnostics: DiagnosticCapture,
}

impl ModbusClient {
    /// Connects to a Modbus TCP endpoint with an explicit unit identifier and timeout.
    ///
    /// # Errors
    ///
    /// Returns an error when the timeout expires or the TCP connection cannot be established.
    pub async fn connect(
        address: SocketAddr,
        unit_id: u8,
        timeout: Duration,
    ) -> RuntimeResult<Self> {
        let stream = tokio::time::timeout(timeout, tokio::net::TcpStream::connect(address))
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| classify_transport(&error))?;
        let diagnostics = DiagnosticCapture::default();
        let context = tokio_modbus::client::tcp::attach_slave(
            RecordingStream::new(stream, diagnostics.clone()),
            Slave(unit_id),
        );
        Ok(Self {
            context: Some(context),
            protocol: ProtocolId::ModbusTcp,
            timeout,
            default_unit: unit_id,
            diagnostics,
        })
    }

    /// Attaches an owned RTU stream using the upstream framing and CRC codec.
    pub fn attach_rtu<T>(stream: T, unit_id: u8, timeout: Duration) -> Self
    where
        T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static,
    {
        let diagnostics = DiagnosticCapture::default();
        let context = tokio_modbus::client::rtu::attach_slave(
            RecordingStream::new(stream, diagnostics.clone()),
            Slave(unit_id),
        );
        Self {
            context: Some(context),
            protocol: ProtocolId::ModbusRtu,
            timeout,
            default_unit: unit_id,
            diagnostics,
        }
    }

    async fn read(
        &mut self,
        area: ModbusArea,
        address: u16,
        quantity: u16,
    ) -> RuntimeResult<DataValue> {
        validate_span(area, address, usize::from(quantity), false)?;
        let context = self.context.as_mut().ok_or_else(|| {
            RuntimeError::Connection("Modbus session is closed; reconnect before sending".into())
        })?;
        let request = match area {
            ModbusArea::Coil => Request::ReadCoils(address, quantity),
            ModbusArea::DiscreteInput => Request::ReadDiscreteInputs(address, quantity),
            ModbusArea::InputRegister => Request::ReadInputRegisters(address, quantity),
            ModbusArea::HoldingRegister => Request::ReadHoldingRegisters(address, quantity),
        };
        // Use the public typed call API: upstream Reader helpers assert lengths in
        // debug builds. Validate decoded response shape without parsing wire frames.
        let response = await_modbus(self.timeout, context.call(request)).await?;
        match (area, response) {
            (ModbusArea::Coil, Response::ReadCoils(mut values))
            | (ModbusArea::DiscreteInput, Response::ReadDiscreteInputs(mut values)) => {
                let expected = usize::from(quantity);
                if values.len() < expected || values.len() > expected.div_ceil(8) * 8 {
                    return Err(invalid_reply("Bit count does not match the requested range"));
                }
                values.truncate(expected);
                Ok(DataValue::List(values.into_iter().map(DataValue::Boolean).collect()))
            }
            (ModbusArea::InputRegister, Response::ReadInputRegisters(values))
            | (ModbusArea::HoldingRegister, Response::ReadHoldingRegisters(values))
                if values.len() == usize::from(quantity) => Ok(register_values(values)),
            _ => Err(invalid_reply("Read shape does not match the requested range")),
        }
    }

    async fn write(
        &mut self,
        area: ModbusArea,
        address: u16,
        value: DataValue,
    ) -> RuntimeResult<DataValue> {
        let context = self.context.as_mut().ok_or_else(|| {
            RuntimeError::Connection("Modbus session is closed; reconnect before sending".into())
        })?;
        match area {
            ModbusArea::Coil => {
                let values = boolean_values(value)?;
                validate_span(area, address, values.len(), true)?;
                let response = await_modbus(self.timeout, context.call(
                    Request::WriteMultipleCoils(address, std::borrow::Cow::Borrowed(&values)),
                )).await?;
                if !matches!(response, Response::WriteMultipleCoils(start, count)
                    if start == address && usize::from(count) == values.len()) {
                    return Err(invalid_reply("Write acknowledgement does not match the sent range; device state is uncertain"));
                }
                Ok(DataValue::List(
                    values.into_iter().map(DataValue::Boolean).collect(),
                ))
            }
            ModbusArea::HoldingRegister => {
                let values = register_input_values(value)?;
                validate_span(area, address, values.len(), true)?;
                let response = await_modbus(self.timeout, context.call(
                    Request::WriteMultipleRegisters(address, std::borrow::Cow::Borrowed(&values)),
                )).await?;
                if !matches!(response, Response::WriteMultipleRegisters(start, count)
                    if start == address && usize::from(count) == values.len()) {
                    return Err(invalid_reply("Write acknowledgement does not match the sent range; device state is uncertain"));
                }
                Ok(register_values(values))
            }
            ModbusArea::DiscreteInput | ModbusArea::InputRegister => {
                Err(RuntimeError::Operation(format!("{area} is read-only")))
            }
        }
    }
}

#[async_trait]
impl ProtocolConnector for ModbusTcpConnector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::ModbusTcp
    }

    async fn connect(&self, options: ConnectionOptions) -> RuntimeResult<Box<dyn ProtocolSession>> {
        let address = options
            .endpoint
            .authority()
            .parse::<SocketAddr>()
            .map_err(|error| RuntimeError::Connection(error.to_string()))?;
        let unit_id = options
            .endpoint
            .options
            .get("unit_id")
            .map_or(Ok(1), |value| value.parse::<u8>())
            .map_err(|error| RuntimeError::Connection(error.to_string()))?;
        Ok(Box::new(
            ModbusClient::connect(address, unit_id, options.timeout).await?,
        ))
    }
}

#[async_trait]
impl ProtocolSession for ModbusClient {
    fn protocol(&self) -> ProtocolId {
        self.protocol.clone()
    }

    async fn execute(&mut self, request: OperationRequest) -> RuntimeResult<OperationResponse> {
        // A cancelled operation drops its transport instead of retaining a stale RTU reply.
        let mut pending = Self {
            context: self.context.take(),
            protocol: self.protocol.clone(),
            timeout: self.timeout,
            default_unit: self.default_unit,
            diagnostics: self.diagnostics.clone(),
        };
        let result = pending.execute_request(request).await;
        self.context = pending.context.take();
        result
    }

    async fn disconnect(&mut self) -> RuntimeResult<()> {
        if let Some(mut context) = self.context.take() {
            tokio::time::timeout(self.timeout, context.disconnect())
                .await
                .map_err(|_| RuntimeError::Timeout)?
                .map_err(|error| RuntimeError::Operation(error.to_string()))?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum ModbusArea {
    Coil,
    DiscreteInput,
    InputRegister,
    HoldingRegister,
}

fn invalid_reply(message: &str) -> RuntimeError {
    RuntimeError::Connection(format!("Invalid Modbus reply: {message}; reconnect before another operation"))
}

fn validate_span(area: ModbusArea, address: u16, count: usize, write: bool) -> RuntimeResult<()> {
    let limit = match (area, write) {
        (ModbusArea::Coil | ModbusArea::DiscreteInput, false) => 2000,
        (ModbusArea::Coil, true) => 1968,
        (ModbusArea::HoldingRegister, true) => 123,
        _ => 125,
    };
    if count == 0 || count > limit || usize::from(address) + count > 65_536 {
        return Err(RuntimeError::Operation(format!(
            "Modbus {area} {} requires 1..{limit} elements without crossing address 65535",
            if write { "write" } else { "read" },
        )));
    }
    Ok(())
}

impl std::fmt::Display for ModbusArea {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Coil => "coil",
            Self::DiscreteInput => "discrete input",
            Self::InputRegister => "input register",
            Self::HoldingRegister => "holding register",
        })
    }
}

fn parse_target(target: &str) -> RuntimeResult<(ModbusArea, u16)> {
    let (area, address) = target.split_once(':').ok_or_else(|| {
        RuntimeError::Operation("target must use <area>:<address>, for example holding:0".into())
    })?;
    let area = match area.trim().to_ascii_lowercase().as_str() {
        "coil" | "coils" => ModbusArea::Coil,
        "discrete" | "discrete-input" | "discrete_inputs" => ModbusArea::DiscreteInput,
        "input" | "input-register" | "input_registers" => ModbusArea::InputRegister,
        "holding" | "holding-register" | "holding_registers" => ModbusArea::HoldingRegister,
        _ => {
            return Err(RuntimeError::Operation(format!(
                "unknown Modbus area {area}"
            )))
        }
    };
    let address = address
        .trim()
        .parse::<u16>()
        .map_err(|error| RuntimeError::Operation(error.to_string()))?;
    Ok((area, address))
}

fn register_values(values: Vec<u16>) -> DataValue {
    DataValue::List(
        values
            .into_iter()
            .map(|value| DataValue::Unsigned(u64::from(value)))
            .collect(),
    )
}

fn boolean_values(value: DataValue) -> RuntimeResult<Vec<bool>> {
    match value {
        DataValue::Boolean(value) => Ok(vec![value]),
        DataValue::List(values) => values
            .into_iter()
            .map(|value| match value {
                DataValue::Boolean(value) => Ok(value),
                _ => Err(RuntimeError::Operation(
                    "coil values must be booleans".into(),
                )),
            })
            .collect(),
        _ => Err(RuntimeError::Operation(
            "coil value must be a boolean or boolean list".into(),
        )),
    }
}

fn register_input_values(value: DataValue) -> RuntimeResult<Vec<u16>> {
    let values = match value {
        DataValue::Unsigned(value) => vec![value],
        DataValue::List(values) => values
            .into_iter()
            .map(|value| match value {
                DataValue::Unsigned(value) => Ok(value),
                _ => Err(RuntimeError::Operation(
                    "register values must be unsigned integers".into(),
                )),
            })
            .collect::<RuntimeResult<Vec<_>>>()?,
        _ => {
            return Err(RuntimeError::Operation(
                "register value must be an unsigned integer or list".into(),
            ))
        }
    };
    values
        .into_iter()
        .map(|value| {
            u16::try_from(value).map_err(|_| {
                RuntimeError::Operation("register values must be between 0 and 65535".into())
            })
        })
        .collect()
}

async fn await_modbus<T>(
    timeout: Duration,
    future: impl std::future::Future<Output = tokio_modbus::Result<T>>,
) -> RuntimeResult<T> {
    tokio::time::timeout(timeout, future)
        .await
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|error| match error {
            tokio_modbus::Error::Transport(error) => classify_transport(&error),
            tokio_modbus::Error::Protocol(error) =>
                RuntimeError::Connection(format!("Invalid Modbus reply: {error}")),
        })?
        .map_err(|exception| RuntimeError::Operation(format!("Modbus device exception: {exception}")))
}

fn classify_transport(error: &std::io::Error) -> RuntimeError {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::TimedOut => RuntimeError::Timeout,
        ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted | ErrorKind::NotConnected
        | ErrorKind::BrokenPipe | ErrorKind::UnexpectedEof =>
            RuntimeError::TransientConnection(error.to_string()),
        // Invalid data and other unqualified failures must not cause retry loops.
        _ => RuntimeError::Connection(format!("Modbus transport: {error}")),
    }
}

impl ModbusClient {
    async fn execute_request(
        &mut self,
        request: OperationRequest,
    ) -> RuntimeResult<OperationResponse> {
        let unit = match request.options.get("unit_id") {
            Some(DataValue::Unsigned(value)) => u8::try_from(*value)
                .map_err(|_| RuntimeError::Operation("Unit must fit in uint8".into()))?,
            Some(_) => return Err(RuntimeError::Operation("Unit must be unsigned".into())),
            None => self.default_unit,
        };
        if self.protocol == ProtocolId::ModbusRtu && !(1..=247).contains(&unit) {
            return Err(RuntimeError::Operation("RTU unit must be 1..247".into()));
        }
        if let Some(context) = self.context.as_mut() {
            context.set_slave(Slave(unit));
        }
        self.diagnostics.begin_operation();
        let (area, address) = parse_target(&request.target)?;
        let result = async {
            let value = match request.operation {
                OperationKind::Read => {
                    let quantity = u16::try_from(request.quantity.unwrap_or(1)).map_err(|_| {
                        RuntimeError::Operation("quantity must fit in a 16-bit Modbus field".into())
                    })?;
                    self.read(area, address, quantity).await?
                }
                OperationKind::Write => {
                    let value = request
                        .value
                        .ok_or_else(|| RuntimeError::Operation("write value is required".into()))?;
                    self.write(area, address, value).await?
                }
                operation => {
                    return Err(RuntimeError::Operation(format!(
                        "operation {operation:?} is not supported by Modbus"
                    )))
                }
            };
            Ok(OperationResponse {
                value,
                diagnostics: self.diagnostics.events(&self.protocol),
            })
        }
        .await;
        let result = if result.is_err() && self.diagnostics.peer_closed() {
            Err(RuntimeError::TransientConnection("Modbus peer closed the stream".into()))
        } else {
            result
        };
        if matches!(result, Err(RuntimeError::Timeout | RuntimeError::Connection(_)
            | RuntimeError::TransientConnection(_))) {
            // Drop uncertain framing, including delayed RTU replies; device exceptions are safe.
            self.context.take();
        }
        result
    }
}
