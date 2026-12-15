use std::time::Duration;

use async_trait::async_trait;
use rustman_iot_api::{
    ConnectionOptions, DataValue, DiagnosticDirection, DiagnosticEvent, OperationKind,
    OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

use crate::frame::{
    build_memory_request, parse_memory_response, read_tcp_frame, write_tcp_frame, FinsRoute,
    TCP_COMMAND_FINS_FRAME, TCP_COMMAND_NODE_ADDRESS,
};
use crate::target::{FinsDataType, FinsTarget};
use crate::value::{decode_values, encode_values, FinsWordOrder};

const DEFAULT_SOURCE_NODE: u8 = 11;
const DEFAULT_DESTINATION_NODE: u8 = 1;
const DEFAULT_UNIT: u8 = 0;

pub struct OmronFinsConnector;

pub struct OmronFinsClient {
    stream: Option<TcpStream>,
    endpoint: String,
    timeout: Duration,
    source_node: u8,
    destination_node: u8,
    unit: u8,
    sid: u8,
    word_order: FinsWordOrder,
}

#[async_trait]
impl ProtocolConnector for OmronFinsConnector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::OmronFins
    }

    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        if options.endpoint.host.trim().is_empty() {
            return Err(RuntimeError::Connection(
                "Omron FINS endpoint host cannot be empty".into(),
            ));
        }
        if options.timeout.is_zero() {
            return Err(RuntimeError::Connection(
                "Omron FINS timeout must be greater than zero".into(),
            ));
        }
        let requested_source = endpoint_u8_option(&options, "source_node", DEFAULT_SOURCE_NODE)?;
        let configured_destination =
            endpoint_u8_option(&options, "destination_node", DEFAULT_DESTINATION_NODE)?;
        let unit = endpoint_u8_option(&options, "unit", DEFAULT_UNIT)?;
        let word_order = options.endpoint.options.get("word_order").map_or(
            Ok(FinsWordOrder::default()),
            |value| {
                FinsWordOrder::parse(value).map_err(|error| {
                    RuntimeError::Connection(error.to_string().replace("operation failed: ", ""))
                })
            },
        )?;
        let endpoint = options.endpoint.authority();
        let address = (options.endpoint.host.as_str(), options.endpoint.port);
        let mut stream = tokio::time::timeout(options.timeout, TcpStream::connect(address))
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| map_connection_io(&error))?;
        stream
            .set_nodelay(true)
            .map_err(|error| map_connection_io(&error))?;

        let handshake_payload = u32::from(requested_source).to_be_bytes();
        tokio::time::timeout(
            options.timeout,
            write_tcp_frame(&mut stream, TCP_COMMAND_NODE_ADDRESS, 0, &handshake_payload),
        )
        .await
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|error| map_connection_io(&error))?;
        let response = tokio::time::timeout(options.timeout, read_tcp_frame(&mut stream))
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| map_connection_io(&error))?;
        if response.command != TCP_COMMAND_NODE_ADDRESS || response.error != 0 {
            return Err(RuntimeError::Connection(format!(
                "Omron FINS node negotiation failed with command {} and error 0x{:08X}",
                response.command, response.error
            )));
        }
        if response.payload.len() < 8 {
            return Err(RuntimeError::Connection(
                "Omron FINS node negotiation returned fewer than 8 bytes".into(),
            ));
        }
        let negotiated_source = node_from_u32(&response.payload[..4], "client")?;
        let negotiated_destination = node_from_u32(&response.payload[4..8], "server")?;

        Ok(Box::new(OmronFinsClient {
            stream: Some(stream),
            endpoint,
            timeout: options.timeout,
            source_node: negotiated_source,
            destination_node: if negotiated_destination == 0 {
                configured_destination
            } else {
                negotiated_destination
            },
            unit,
            sid: 0,
            word_order,
        }))
    }
}

#[async_trait]
impl ProtocolSession for OmronFinsClient {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::OmronFins
    }

    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        let data_type = text_option(&request, "data_type")?;
        let target = FinsTarget::parse(&request.target)?.with_data_type(data_type.as_deref())?;
        let word_order = match text_option(&request, "word_order")? {
            Some(value) => FinsWordOrder::parse(&value)?,
            None => self.word_order,
        };
        match request.operation {
            OperationKind::Read => {
                self.read(target, request.quantity.unwrap_or(1), word_order)
                    .await
            }
            OperationKind::Write => self.write(target, request.value, word_order).await,
            operation => Err(RuntimeError::Operation(format!(
                "Omron FINS operation {operation:?} is not implemented yet"
            ))),
        }
    }

    async fn disconnect(&mut self) -> Result<()> {
        if let Some(mut stream) = self.stream.take() {
            stream
                .shutdown()
                .await
                .map_err(|error| RuntimeError::Connection(error.to_string()))?;
        }
        Ok(())
    }
}

impl OmronFinsClient {
    async fn read(
        &mut self,
        target: FinsTarget,
        quantity: u32,
        word_order: FinsWordOrder,
    ) -> Result<OperationResponse> {
        let quantity = usize::try_from(quantity)
            .map_err(|_| RuntimeError::Operation("Omron FINS read is too large".into()))?;
        if quantity == 0 {
            return Err(RuntimeError::Operation(
                "Omron FINS read quantity must be greater than zero".into(),
            ));
        }
        let count = if target.data_type == FinsDataType::Bool {
            quantity
        } else {
            target
                .data_type
                .words()
                .checked_mul(quantity)
                .ok_or_else(|| RuntimeError::Operation("Omron FINS read is too large".into()))?
        };
        let count = u16::try_from(count).map_err(|_| {
            RuntimeError::Operation("Omron FINS read cannot exceed 65535 words or bits".into())
        })?;
        let (data, diagnostics) = self.exchange(false, target, count, &[]).await?;
        let value = if target.data_type == FinsDataType::Bool {
            if data.len() != usize::from(count) {
                return Err(RuntimeError::Operation(format!(
                    "Omron FINS bit response contained {} values; expected {count}",
                    data.len()
                )));
            }
            collapse_values(
                data.iter()
                    .map(|value| DataValue::Boolean(*value != 0))
                    .collect(),
            )
        } else {
            decode_values(&data, target.data_type, quantity, word_order)?
        };
        Ok(OperationResponse { value, diagnostics })
    }

    async fn write(
        &mut self,
        target: FinsTarget,
        value: Option<DataValue>,
        word_order: FinsWordOrder,
    ) -> Result<OperationResponse> {
        let value = value
            .ok_or_else(|| RuntimeError::Operation("Omron FINS write requires a value".into()))?;
        let data = if target.data_type == FinsDataType::Bool {
            encode_bits(&value)?
        } else {
            encode_values(value.clone(), target.data_type, word_order)?
        };
        let count = if target.data_type == FinsDataType::Bool {
            data.len()
        } else {
            data.len() / 2
        };
        let count = u16::try_from(count).map_err(|_| {
            RuntimeError::Operation("Omron FINS write cannot exceed 65535 words or bits".into())
        })?;
        let (response_data, diagnostics) = self.exchange(true, target, count, &data).await?;
        if !response_data.is_empty() {
            return Err(RuntimeError::Operation(
                "Omron FINS write response unexpectedly contained data".into(),
            ));
        }
        Ok(OperationResponse { value, diagnostics })
    }

    async fn exchange(
        &mut self,
        write: bool,
        target: FinsTarget,
        count: u16,
        data: &[u8],
    ) -> Result<(Vec<u8>, Vec<DiagnosticEvent>)> {
        self.sid = self.sid.wrapping_add(1);
        let sid = self.sid;
        let fins_request = build_memory_request(
            FinsRoute {
                source_node: self.source_node,
                destination_node: self.destination_node,
                unit: self.unit,
                sid,
            },
            write,
            target,
            count,
            data,
        );
        // Cancellation or partial I/O must not leave bytes for a later SID.
        let mut stream = self
            .stream
            .take()
            .ok_or_else(|| RuntimeError::Connection("Omron FINS session is disconnected".into()))?;
        let raw_request = tokio::time::timeout(
            self.timeout,
            write_tcp_frame(&mut stream, TCP_COMMAND_FINS_FRAME, 0, &fins_request),
        )
        .await
        .map_err(|_| interrupted_exchange(write, "send timed out"))?
        .map_err(|error| interrupted_exchange(write, &error.to_string()))?;
        let response = tokio::time::timeout(self.timeout, read_tcp_frame(&mut stream))
            .await
            .map_err(|_| interrupted_exchange(write, "response timed out"))?
            .map_err(|error| interrupted_exchange(write, &error.to_string()))?;
        if response.command != TCP_COMMAND_FINS_FRAME && response.command != 0 {
            return Err(interrupted_exchange(write, &format!(
                "Omron FINS/TCP response used unexpected command {}",
                response.command
            )));
        }
        if response.error != 0 {
            self.stream = Some(stream);
            return Err(RuntimeError::Operation(format!(
                "Omron FINS/TCP response returned error 0x{:08X}",
                response.error
            )));
        }
        let command = [0x01, if write { 0x02 } else { 0x01 }];
        let data = match parse_memory_response(&response.payload, sid, command) {
            Ok(data) => data.to_vec(),
            Err(error) if error.kind() == std::io::ErrorKind::Other => {
                // A correlated PLC end code is a completed failure, not interrupted I/O.
                self.stream = Some(stream);
                return Err(map_operation_io(&error));
            }
            Err(error) => return Err(interrupted_exchange(write, &error.to_string())),
        };
        self.stream = Some(stream);
        let diagnostics = vec![
            DiagnosticEvent {
                direction: DiagnosticDirection::Request,
                summary: format!(
                    "FINS {} {} via {} ({})",
                    if write { "write" } else { "read" },
                    target.area.label(),
                    self.endpoint,
                    self.word_order.label()
                ),
                raw: raw_request,
            },
            DiagnosticEvent {
                direction: DiagnosticDirection::Response,
                summary: format!("FINS response received for SID {sid}"),
                raw: response.raw,
            },
        ];
        Ok((data, diagnostics))
    }
}

fn interrupted_exchange(write: bool, reason: &str) -> RuntimeError {
    RuntimeError::Connection(format!(
        "FINS exchange interrupted: {reason}; session closed, reconnect explicitly. {}",
        if write { "Write outcome unknown; never replay automatically." } else { "No retry performed." }
    ))
}

fn encode_bits(value: &DataValue) -> Result<Vec<u8>> {
    match value {
        DataValue::Boolean(value) => Ok(vec![u8::from(*value)]),
        DataValue::List(values) if !values.is_empty() => values
            .iter()
            .map(|value| match value {
                DataValue::Boolean(value) => Ok(u8::from(*value)),
                _ => Err(RuntimeError::Operation(
                    "Omron FINS bit writes require boolean values".into(),
                )),
            })
            .collect(),
        _ => Err(RuntimeError::Operation(
            "Omron FINS bit writes require a boolean or non-empty boolean list".into(),
        )),
    }
}

fn collapse_values(mut values: Vec<DataValue>) -> DataValue {
    if values.len() == 1 {
        values.pop().expect("one FINS value")
    } else {
        DataValue::List(values)
    }
}

fn endpoint_u8_option(options: &ConnectionOptions, key: &str, default: u8) -> Result<u8> {
    options
        .endpoint
        .options
        .get(key)
        .map_or(Ok(default), |value| {
            value.parse::<u8>().map_err(|error| {
                RuntimeError::Connection(format!(
                    "Omron FINS {key} must be an unsigned 8-bit integer: {error}"
                ))
            })
        })
}

fn text_option(request: &OperationRequest, key: &str) -> Result<Option<String>> {
    match request.options.get(key) {
        None => Ok(None),
        Some(DataValue::Text(value)) => Ok(Some(value.clone())),
        Some(_) => Err(RuntimeError::Operation(format!(
            "Omron FINS option '{key}' must be text"
        ))),
    }
}

fn node_from_u32(bytes: &[u8], label: &str) -> Result<u8> {
    let value = u32::from_be_bytes(bytes.try_into().expect("node size"));
    u8::try_from(value).map_err(|_| {
        RuntimeError::Connection(format!(
            "Omron FINS {label} node {value} does not fit in one byte"
        ))
    })
}

fn map_connection_io(error: &std::io::Error) -> RuntimeError {
    if is_timeout(error) {
        RuntimeError::Timeout
    } else {
        RuntimeError::Connection(error.to_string())
    }
}

fn map_operation_io(error: &std::io::Error) -> RuntimeError {
    if is_timeout(error) {
        RuntimeError::Timeout
    } else {
        RuntimeError::Operation(error.to_string())
    }
}

fn is_timeout(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    )
}
