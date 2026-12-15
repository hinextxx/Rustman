use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use opcua::client::{ClientBuilder, IdentityToken, Session};
use opcua::crypto::SecurityPolicy;
use opcua::types::{MessageSecurityMode, NodeId, ReadValueId, TimestampsToReturn, WriteValue};
use rustman_iot_api::{
    ConnectionOptions, DataValue, DiagnosticDirection, DiagnosticEvent, OperationKind,
    OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::value::{from_variant, to_variant};
mod advanced;
mod monitoring;
mod security;
mod failure;
use failure::connection_failure;

pub struct OpcUaConnector;

pub struct OpcUaClient {
    session: Arc<Session>,
    event_loop: Option<JoinHandle<opcua::types::StatusCode>>,
    timeout: Duration,
    endpoint_url: String,
    groups: BTreeMap<String, monitoring::MonitorGroup>,
    next_monitor_handle: u32,
    browse_cursor: Option<(String, opcua::types::ByteString)>,
    endpoints: Vec<opcua::types::EndpointDescription>,
}

impl Drop for OpcUaClient {
    fn drop(&mut self) {
        if let Some(task) = self.event_loop.take() {
            task.abort();
        }
    }
}

struct ConnectingTask(Option<JoinHandle<opcua::types::StatusCode>>);
impl Drop for ConnectingTask {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
        }
    }
}

#[async_trait]
impl ProtocolConnector for OpcUaConnector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::OpcUa
    }

    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        let endpoint_url = endpoint_url(&options)?;
        let identity = identity_token(&options.endpoint.options);
        let (policy, mode, builder) = security::configure(&options)?;
        let mut client = builder
            .application_name("Rustman Industrial Client")
            .application_uri("urn:rustman:industrial:client")
            .product_uri("urn:rustman:industrial")
            .trust_server_certs(false)
            .verify_server_certs(true)
            .max_message_size(4 * 1024 * 1024)
            .create_sample_keypair(false)
            .session_retry_limit(0)
            .client()
            .map_err(|errors| RuntimeError::Connection(errors.join("; ")))?;

        let endpoints = timeout(
            options.timeout,
            client.get_endpoints(endpoint_url.as_str(), &[], &[]),
        )
        .await
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|error| connection_failure(error.status()))?;
        if endpoints.len() > 128 {
            return Err(RuntimeError::Connection(
                "OPC UA discovery exceeds 128 endpoints".into(),
            ));
        }
        let token_type = if matches!(identity, IdentityToken::Anonymous) {
            opcua::types::UserTokenType::Anonymous
        } else {
            opcua::types::UserTokenType::UserName
        };
        let token_policy = endpoints
            .iter()
            .filter(|endpoint| {
                endpoint.security_mode == mode
                    && SecurityPolicy::from_uri(endpoint.security_policy_uri.as_ref()) == policy
            })
            .find_map(|endpoint| endpoint.find_policy(token_type))
            .cloned()
            .ok_or_else(|| {
                RuntimeError::Connection(
                    "The server does not offer the selected OPC UA security and identity policy"
                        .into(),
                )
            })?;

        let connecting = client.connect_to_matching_endpoint(
            (endpoint_url.as_str(), policy.to_str(), mode, token_policy),
            identity,
        );
        let (session, event_loop) = timeout(options.timeout, connecting)
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| connection_failure(error.status()))?;
        let mut event_loop = ConnectingTask(Some(event_loop.spawn()));
        let connected = tokio::select! {
            biased;
            result = event_loop.0.as_mut().expect("connecting task") => {
                event_loop.0.take();
                return Err(result.map_or_else(
                    |error| RuntimeError::Connection(error.to_string()),
                    connection_failure,
                ));
            }
            result = timeout(options.timeout, session.wait_for_connection()) => {
                result.map_err(|_| RuntimeError::Timeout)?
            }
        };
        if !connected {
            return Err(RuntimeError::Connection(
                "OPC UA session closed before connecting".into(),
            ));
        }

        Ok(Box::new(OpcUaClient {
            session,
            event_loop: event_loop.0.take(),
            timeout: options.timeout,
            endpoint_url,
            groups: BTreeMap::new(),
            next_monitor_handle: 1,
            browse_cursor: None,
            endpoints,
        }))
    }
}

#[async_trait]
impl ProtocolSession for OpcUaClient {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::OpcUa
    }

    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        if self
            .event_loop
            .as_ref()
            .is_none_or(tokio::task::JoinHandle::is_finished)
        {
            if let Some(task) = self.event_loop.take() {
                if let Ok(status) = task.await {
                    return Err(connection_failure(status));
                }
            }
            return Err(RuntimeError::Connection(
                "OPC UA event loop closed; reconnect before sending".into(),
            ));
        }
        match request.operation {
            OperationKind::Discover => self.discover(&request).await,
            OperationKind::Subscribe => self.subscribe(&request).await,
            OperationKind::Unsubscribe => self.unsubscribe(&request).await,
            OperationKind::Read
                if request.options.contains_key("nodes")
                    || request.options.contains_key("metadata")
                    || request.options.contains_key("subscription") =>
            {
                self.read_set(&request).await
            }
            OperationKind::Read => self.read(&request.target).await,
            OperationKind::Write => {
                let value = request.value.ok_or_else(|| {
                    RuntimeError::Operation("OPC UA write requires a value".into())
                })?;
                let data_type = string_option(&request.options, "data_type")?;
                self.write(&request.target, value, data_type.as_deref())
                    .await
            }
        }
    }

    async fn disconnect(&mut self) -> Result<()> {
        let disconnect = timeout(self.timeout, self.session.disconnect())
            .await
            .map_err(|_| RuntimeError::Timeout)
            .and_then(|result| result.map_err(|error| RuntimeError::Connection(error.to_string())));
        if let Some(mut event_loop) = self.event_loop.take() {
            if timeout(self.timeout, &mut event_loop).await.is_err() {
                event_loop.abort();
                let _ = event_loop.await;
                return Err(RuntimeError::Timeout);
            }
        }
        disconnect
    }
}

impl OpcUaClient {
    async fn read(&self, target: &str) -> Result<OperationResponse> {
        let node_id = parse_node_id(target)?;
        let read_values = [ReadValueId::from(node_id)];
        let read = self
            .session
            .read(&read_values, TimestampsToReturn::Both, 0.0);
        let mut values = timeout(self.timeout, read)
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| RuntimeError::Operation(error.to_string()))?;
        let value = values
            .pop()
            .ok_or_else(|| RuntimeError::Operation("OPC UA read returned no values".into()))?;
        if let Some(status) = value.status.filter(opcua::types::StatusCode::is_bad) {
            return Err(RuntimeError::Operation(format!(
                "OPC UA read failed with status {status}"
            )));
        }
        let value = value.value.map_or(DataValue::Null, from_variant);
        Ok(OperationResponse {
            value,
            diagnostics: request_diagnostics(&self.endpoint_url, "Read", target, "ReadResponse"),
        })
    }

    async fn write(
        &self,
        target: &str,
        value: DataValue,
        data_type: Option<&str>,
    ) -> Result<OperationResponse> {
        let node_id = parse_node_id(target)?;
        let response_value = value.clone();
        let value = to_variant(value, data_type)?;
        let write_values = [WriteValue::value_attr(node_id, value)];
        let write = self.session.write(&write_values);
        let statuses = timeout(self.timeout, write)
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|error| RuntimeError::Operation(error.to_string()))?;
        let status = statuses
            .first()
            .copied()
            .ok_or_else(|| RuntimeError::Operation("OPC UA write returned no status".into()))?;
        if status.is_bad() {
            return Err(RuntimeError::Operation(format!(
                "OPC UA write failed with status {status}"
            )));
        }
        Ok(OperationResponse {
            value: response_value,
            diagnostics: request_diagnostics(&self.endpoint_url, "Write", target, "WriteResponse"),
        })
    }
}

fn endpoint_url(options: &ConnectionOptions) -> Result<String> {
    let path = options
        .endpoint
        .options
        .get("path")
        .map_or("/", String::as_str)
        .trim();
    let path = if path.is_empty() {
        "/".to_owned()
    } else if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    if options.endpoint.host.trim().is_empty() {
        return Err(RuntimeError::Connection(
            "OPC UA endpoint host cannot be empty".into(),
        ));
    }
    Ok(format!(
        "opc.tcp://{}:{}{path}",
        options.endpoint.host.trim(),
        options.endpoint.port
    ))
}

fn identity_token(options: &BTreeMap<String, String>) -> IdentityToken {
    match options.get("username") {
        Some(username) if !username.is_empty() => IdentityToken::new_user_name(
            username,
            options.get("password").cloned().unwrap_or_default(),
        ),
        _ => IdentityToken::Anonymous,
    }
}

fn parse_node_id(target: &str) -> Result<NodeId> {
    NodeId::from_str(target.trim()).map_err(|error| {
        RuntimeError::Operation(format!("invalid OPC UA node id '{target}': {error}"))
    })
}

fn string_option(options: &BTreeMap<String, DataValue>, key: &str) -> Result<Option<String>> {
    match options.get(key) {
        None => Ok(None),
        Some(DataValue::Text(value)) => Ok(Some(value.clone())),
        Some(_) => Err(RuntimeError::Operation(format!(
            "OPC UA option '{key}' must be text"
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
