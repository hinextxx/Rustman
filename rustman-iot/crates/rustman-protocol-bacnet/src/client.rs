use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bacnet_client::client::BACnetClient;
use bacnet_encoding::primitives::{decode_application_value, encode_property_value};
use bacnet_transport::bip::BipTransport;
use bytes::BytesMut;
use rustman_iot_api::{
    ConnectionOptions, DataValue, DiagnosticDirection, DiagnosticEvent, OperationKind,
    OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};
use tokio::time::timeout;

use crate::target::{parse_target, BacnetTarget};
use crate::value::{from_property_value, to_property_value};
mod workflows;
mod cov;

pub struct BacnetIpConnector;

pub struct BacnetIpClient {
    client: Arc<BACnetClient<BipTransport>>,
    destination_mac: [u8; 6],
    endpoint: String,
    timeout: Duration,
    local_interface: Ipv4Addr,
    cov: cov::CovState,
}

impl BacnetIpClient {
    async fn read(&self, target: BacnetTarget) -> Result<DataValue> {
        let response = timeout(
            self.timeout,
            self.client.read_property(
                &self.destination_mac,
                target.object_identifier,
                target.property_identifier,
                target.array_index,
            ),
        )
        .await
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|error| match error {
            bacnet_types::error::Error::Timeout(_) => RuntimeError::Timeout,
            bacnet_types::error::Error::Transport(error) => RuntimeError::Connection(error.to_string()),
            error => RuntimeError::Operation(error.to_string()),
        })?;

        decode_property_values(&response.property_value)
    }

    async fn write(&self, target: BacnetTarget, request: &OperationRequest) -> Result<DataValue> {
        let data_type = text_option(request, "data_type")?;
        let priority = priority_option(request)?;
        let value = request
            .value
            .clone()
            .ok_or_else(|| RuntimeError::Operation("BACnet write requires a value".into()))?;
        let property_value = to_property_value(value, data_type.as_deref())?;
        let mut encoded = BytesMut::new();
        encode_property_value(&mut encoded, &property_value)
            .map_err(|error| RuntimeError::Operation(error.to_string()))?;

        timeout(
            self.timeout,
            self.client.write_property(
                &self.destination_mac,
                target.object_identifier,
                target.property_identifier,
                target.array_index,
                encoded.to_vec(),
                priority,
            ),
        )
        .await
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|error| RuntimeError::Operation(error.to_string()))?;

        Ok(from_property_value(property_value))
    }
}

#[async_trait]
impl ProtocolConnector for BacnetIpConnector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::BacnetIp
    }

    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        let remote_ip = parse_ipv4(&options.endpoint.host, "endpoint host")?;
        let local_interface =
            endpoint_ipv4_option(&options, "local_interface", Ipv4Addr::UNSPECIFIED)?;
        let local_port = endpoint_u16_option(&options, "local_port", 0)?;
        let broadcast_address =
            endpoint_ipv4_option(&options, "broadcast_address", Ipv4Addr::BROADCAST)?;
        let apdu_timeout_ms = u64::try_from(options.timeout.as_millis()).unwrap_or(u64::MAX);
        let client = timeout(
            options.timeout,
            BACnetClient::bip_builder()
                .interface(local_interface)
                .port(local_port)
                .broadcast_address(broadcast_address)
                .apdu_timeout_ms(apdu_timeout_ms)
                // Do not replay a write whose acknowledgment may have been lost.
                .apdu_retries(0)
                .build(),
        )
        .await
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|error| RuntimeError::Connection(error.to_string()))?;

        let cov = cov::CovState::new(&client);
        Ok(Box::new(BacnetIpClient {
            client: Arc::new(client),
            destination_mac: bip_mac(remote_ip, options.endpoint.port),
            endpoint: options.endpoint.authority(),
            timeout: options.timeout,
            local_interface,
            cov,
        }))
    }
}

#[async_trait]
impl ProtocolSession for BacnetIpClient {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::BacnetIp
    }

    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        if let Some(DataValue::Text(command)) = request.options.get("bacnet_command") {
            if command.len() > 16 * 1024 {
                return Err(RuntimeError::Operation("BACnet command exceeds 16 KiB".into()));
            }
            let command: rustman_iot_api::bacnet::BacnetCommand = serde_json::from_str(command)
                .map_err(|e| RuntimeError::Operation(e.to_string()))?;
            command.validate().map_err(RuntimeError::Operation)?;
            let reply = self.workflow(command).await?;
            return Ok(OperationResponse { value: reply.value().map_err(RuntimeError::Operation)?, diagnostics: Vec::new() });
        }
        let target = parse_target(&request.target)?;
        let (value, operation) = match request.operation {
            OperationKind::Read => (self.read(target).await?, "ReadProperty"),
            OperationKind::Write => (self.write(target, &request).await?, "WriteProperty"),
            operation => {
                return Err(RuntimeError::Operation(format!(
                    "BACnet/IP operation {operation:?} is not implemented yet"
                )))
            }
        };
        Ok(OperationResponse {
            value,
            diagnostics: request_diagnostics(&self.endpoint, operation, &request.target),
        })
    }

    async fn disconnect(&mut self) -> Result<()> {
        // Finite leases bound remote state even when the peer cannot acknowledge cleanup.
        let cleanup = self.stop_cov().await;
        let client = Arc::get_mut(&mut self.client).ok_or_else(|| RuntimeError::Connection("COV task still owns the BACnet socket".into()))?;
        let closed = timeout(self.timeout, client.stop())
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| RuntimeError::Connection(error.to_string()));
        closed.and(cleanup)
    }
}

fn decode_property_values(data: &[u8]) -> Result<DataValue> {
    if data.len() > 64 * 1024 {
        return Err(RuntimeError::Operation("BACnet property exceeds 64 KiB".into()));
    }
    if data.is_empty() {
        return Ok(DataValue::Null);
    }
    let mut offset = 0;
    let mut values = Vec::new();
    while offset < data.len() {
        if values.len() >= 256 { return Err(RuntimeError::Operation("BACnet property exceeds 256 values; use array indexes".into())); }
        let (value, next_offset) = decode_application_value(data, offset)
            .map_err(|error| RuntimeError::Operation(error.to_string()))?;
        if next_offset <= offset {
            return Err(RuntimeError::Operation(
                "BACnet decoder did not advance through the property value".into(),
            ));
        }
        values.push(from_property_value(value));
        offset = next_offset;
    }
    if values.len() == 1 {
        Ok(values.pop().expect("single decoded value"))
    } else {
        Ok(DataValue::List(values))
    }
}

fn parse_ipv4(value: &str, label: &str) -> Result<Ipv4Addr> {
    value.trim().parse::<Ipv4Addr>().map_err(|error| {
        RuntimeError::Connection(format!(
            "BACnet/IP {label} must be an IPv4 address: {error}"
        ))
    })
}

fn endpoint_ipv4_option(
    options: &ConnectionOptions,
    key: &str,
    default: Ipv4Addr,
) -> Result<Ipv4Addr> {
    options
        .endpoint
        .options
        .get(key)
        .map_or(Ok(default), |value| parse_ipv4(value, key))
}

fn endpoint_u16_option(options: &ConnectionOptions, key: &str, default: u16) -> Result<u16> {
    options
        .endpoint
        .options
        .get(key)
        .map_or(Ok(default), |value| {
            value.parse::<u16>().map_err(|error| {
                RuntimeError::Connection(format!("BACnet/IP {key} must be a port number: {error}"))
            })
        })
}

fn bip_mac(ip: Ipv4Addr, port: u16) -> [u8; 6] {
    let octets = ip.octets();
    let port = port.to_be_bytes();
    [octets[0], octets[1], octets[2], octets[3], port[0], port[1]]
}

fn text_option(request: &OperationRequest, key: &str) -> Result<Option<String>> {
    match request.options.get(key) {
        None => Ok(None),
        Some(DataValue::Text(value)) => Ok(Some(value.clone())),
        Some(_) => Err(RuntimeError::Operation(format!(
            "BACnet option '{key}' must be text"
        ))),
    }
}

fn priority_option(request: &OperationRequest) -> Result<Option<u8>> {
    match request.options.get("priority") {
        None => Ok(None),
        Some(DataValue::Unsigned(value)) => {
            let priority = u8::try_from(*value).map_err(|_| {
                RuntimeError::Operation("BACnet priority must be between 1 and 16".into())
            })?;
            if (1..=16).contains(&priority) {
                Ok(Some(priority))
            } else {
                Err(RuntimeError::Operation(
                    "BACnet priority must be between 1 and 16".into(),
                ))
            }
        }
        Some(_) => Err(RuntimeError::Operation(
            "BACnet option 'priority' must be an unsigned integer".into(),
        )),
    }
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
