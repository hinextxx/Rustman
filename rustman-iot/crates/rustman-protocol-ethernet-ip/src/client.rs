use std::time::Duration;

use async_trait::async_trait;
use rust_ethernet_ip::EipClient;
use rustman_iot_api::{
    ConnectionOptions, DataValue, DiagnosticDirection, DiagnosticEvent, OperationKind,
    OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};
use tokio::time::timeout;

use crate::value::{from_plc_value, to_plc_value};

pub struct EthernetIpConnector;

pub struct EthernetIpClient {
    client: EipClient,
    timeout: Duration,
    endpoint: String,
}

#[async_trait]
impl ProtocolConnector for EthernetIpConnector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::EthernetIp
    }

    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        if options.endpoint.host.trim().is_empty() {
            return Err(RuntimeError::Connection(
                "EtherNet/IP endpoint host cannot be empty".into(),
            ));
        }
        let endpoint = options.endpoint.authority();
        let client = timeout(options.timeout, EipClient::connect(&endpoint))
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| RuntimeError::Connection(error.to_string()))?;
        Ok(Box::new(EthernetIpClient {
            client,
            timeout: options.timeout,
            endpoint,
        }))
    }
}

#[async_trait]
impl ProtocolSession for EthernetIpClient {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::EthernetIp
    }

    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        let target = validate_target(&request.target)?;
        match request.operation {
            OperationKind::Read => {
                let value = timeout(self.timeout, self.client.read_tag(target))
                    .await
                    .map_err(|_| RuntimeError::Timeout)?
                    .map_err(|error| RuntimeError::Operation(error.to_string()))?;
                Ok(OperationResponse {
                    value: from_plc_value(value),
                    diagnostics: request_diagnostics(
                        &self.endpoint,
                        "Read Tag",
                        target,
                        "Read Tag response",
                    ),
                })
            }
            OperationKind::Write => {
                let data_type = text_option(&request, "data_type")?;
                let value = request.value.ok_or_else(|| {
                    RuntimeError::Operation("EtherNet/IP write requires a value".into())
                })?;
                let value = to_plc_value(value, data_type.as_deref())?;
                timeout(self.timeout, self.client.write_tag(target, value.clone()))
                    .await
                    .map_err(|_| RuntimeError::Timeout)?
                    .map_err(|error| RuntimeError::Operation(error.to_string()))?;
                Ok(OperationResponse {
                    value: from_plc_value(value),
                    diagnostics: request_diagnostics(
                        &self.endpoint,
                        "Write Tag",
                        target,
                        "Write Tag response",
                    ),
                })
            }
            operation => Err(RuntimeError::Operation(format!(
                "EtherNet/IP operation {operation:?} is not implemented yet"
            ))),
        }
    }

    async fn disconnect(&mut self) -> Result<()> {
        timeout(self.timeout, self.client.unregister_session())
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| RuntimeError::Connection(error.to_string()))
    }
}

fn validate_target(target: &str) -> Result<&str> {
    let target = target.trim();
    if target.is_empty() {
        Err(RuntimeError::Operation(
            "EtherNet/IP tag name cannot be empty".into(),
        ))
    } else {
        Ok(target)
    }
}

fn text_option(request: &OperationRequest, key: &str) -> Result<Option<String>> {
    match request.options.get(key) {
        None => Ok(None),
        Some(DataValue::Text(value)) => Ok(Some(value.clone())),
        Some(_) => Err(RuntimeError::Operation(format!(
            "EtherNet/IP option '{key}' must be text"
        ))),
    }
}

fn request_diagnostics(
    endpoint: &str,
    operation: &str,
    target: &str,
    response: &str,
) -> Vec<DiagnosticEvent> {
    vec![
        DiagnosticEvent {
            direction: DiagnosticDirection::Request,
            summary: format!("{operation} {target} via {endpoint}"),
            raw: Vec::new(),
        },
        DiagnosticEvent {
            direction: DiagnosticDirection::Response,
            summary: response.into(),
            raw: Vec::new(),
        },
    ]
}
