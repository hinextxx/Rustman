use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use opcua::crypto::SecurityPolicy;
use opcua::server::address_space::VariableBuilder;
use opcua::server::diagnostics::NamespaceMetadata;
use opcua::server::node_manager::memory::{simple_node_manager, SimpleNodeManager};
use opcua::server::{ServerBuilder, ServerEndpoint, ANONYMOUS_USER_TOKEN_ID};
use opcua::server::address_space::NodeType;
use opcua::types::{DataEncoding, DataTypeId, DateTime, MessageSecurityMode, NodeId, NumericRange, StatusCode, TimestampsToReturn};
use rustman_iot_api::{
    simulation::{SimulationCapabilities, SimulationNativeMetadata, SimulationObservation},
    DataValue, ProtocolId, SimulatorDataPoint, SimulatorPointAccess,
};
use rustman_iot_simulator::{
    simulation::{ApplyFailure, SimulationTarget, TargetFuture},
    SimulatorDescriptor, SimulatorError, SimulatorHandle,
};
use thiserror::Error;
use tokio::net::TcpListener;

pub const SIMULATOR_NAMESPACE: &str = "urn:rustman:opcua:simulator";

#[derive(Clone, Debug)]
pub struct OpcUaSimulatorConfig {
    pub bind: SocketAddr,
    pub endpoint_path: String,
    pub points: Vec<SimulatorDataPoint>,
}

impl Default for OpcUaSimulatorConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:0".parse().expect("static socket address"),
            endpoint_path: "/".into(),
            points: Vec::new(),
        }
    }
}

#[derive(Debug, Error)]
pub enum OpcUaSimulatorStartError {
    #[error("failed to bind OPC UA simulator: {0}")]
    Bind(#[from] std::io::Error),
    #[error("failed to build OPC UA simulator: {0}")]
    Build(String),
}

pub struct OpcUaSimulator {
    address: SocketAddr,
    endpoint_path: String,
    namespace_index: u16,
    handle: SimulatorHandle,
    node_manager: Arc<SimpleNodeManager>,
    subscriptions: Arc<opcua::server::SubscriptionCache>,
    points: Vec<SimulatorDataPoint>,
}

impl OpcUaSimulator {
    /// Starts a local anonymous OPC UA server with deterministic writable nodes.
    ///
    /// # Errors
    ///
    /// Returns an error when binding or constructing the server fails.
    pub async fn start(config: OpcUaSimulatorConfig) -> Result<Self, OpcUaSimulatorStartError> {
        let listener = TcpListener::bind(config.bind).await?;
        let address = listener.local_addr()?;
        let endpoint_path = normalize_path(&config.endpoint_path);
        let discovery_url = format!(
            "opc.tcp://{}:{}{endpoint_path}",
            address.ip(),
            address.port()
        );
        let (server, server_handle) = ServerBuilder::new()
            .application_name("Rustman OPC UA Simulator")
            .application_uri("urn:rustman:opcua:simulator:server")
            .product_uri("urn:rustman:industrial")
            .create_sample_keypair(false)
            .pki_dir(std::env::temp_dir().join("rustman-opcua-server"))
            .host(address.ip().to_string())
            .port(address.port())
            .add_endpoint(
                "rustman",
                ServerEndpoint::new(
                    endpoint_path.clone(),
                    SecurityPolicy::None,
                    MessageSecurityMode::None,
                    &[ANONYMOUS_USER_TOKEN_ID.to_owned()],
                ),
            )
            .discovery_urls(vec![discovery_url])
            .with_node_manager(simple_node_manager(
                NamespaceMetadata {
                    namespace_uri: SIMULATOR_NAMESPACE.to_owned(),
                    ..NamespaceMetadata::default()
                },
                "rustman-simulator",
            ))
            .trust_client_certs(true)
            .diagnostics_enabled(true)
            .build()
            .map_err(OpcUaSimulatorStartError::Build)?;
        let node_manager = server_handle
            .node_managers()
            .get_of_type::<SimpleNodeManager>()
            .ok_or_else(|| {
                OpcUaSimulatorStartError::Build("simple node manager is unavailable".into())
            })?;
        let namespace_index = server_handle
            .get_namespace_index(SIMULATOR_NAMESPACE)
            .ok_or_else(|| {
                OpcUaSimulatorStartError::Build("simulator namespace is unavailable".into())
            })?;
        let points = if config.points.is_empty() {
            default_points()
        } else {
            config
                .points
                .into_iter()
                .filter(|point| point.enabled)
                .collect()
        };
        add_simulator_nodes(namespace_index, &node_manager, &points)?;
        let simulation_points = points.clone();
        let subscriptions = server.subscriptions();

        let descriptor = SimulatorDescriptor {
            id: format!("opc-ua-{address}"),
            protocol: ProtocolId::OpcUa,
            address,
        };
        let cancellation_handle = server_handle.clone();
        let server_node_manager = node_manager.clone();
        let handle = SimulatorHandle::spawn_cancellable(
            descriptor,
            move |cancellation| async move {
                let run = server.run_with(listener);
                tokio::pin!(run);
                tokio::select! {
                    result = &mut run => result.map_err(SimulatorError::Task),
                    () = cancellation.cancelled() => {
                        cancellation_handle.cancel();
                        run.await.map_err(SimulatorError::Task)
                    }
                }
            },
        );

        Ok(Self {
            address,
            endpoint_path,
            namespace_index,
            handle,
            node_manager: server_node_manager,
            subscriptions,
            points: simulation_points,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn endpoint_path(&self) -> &str {
        &self.endpoint_path
    }

    pub fn namespace_index(&self) -> u16 {
        self.namespace_index
    }

    pub fn simulation_target(&self) -> Arc<dyn SimulationTarget> {
        Arc::new(Target {
            node_manager: self.node_manager.clone(),
            subscriptions: self.subscriptions.clone(),
            namespace_index: self.namespace_index,
            updates: Mutex::new(std::collections::BTreeMap::new()),
        })
    }

    pub fn points(&self) -> &[SimulatorDataPoint] {
        &self.points
    }

    /// Stops the local server and waits for its task to finish.
    ///
    /// # Errors
    ///
    /// Returns an error when the server task fails.
    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        self.handle.shutdown().await
    }
}

struct Target {
    node_manager: Arc<SimpleNodeManager>,
    subscriptions: Arc<opcua::server::SubscriptionCache>,
    namespace_index: u16,
    updates: Mutex<std::collections::BTreeMap<String, u64>>,
}

impl Target {
    fn node_id(&self, point: &SimulatorDataPoint) -> NodeId {
        NodeId::new(self.namespace_index, profile_node_id(&point.target))
    }
}

impl SimulationTarget for Target {
    fn capabilities(&self) -> SimulationCapabilities {
        SimulationCapabilities::for_protocol("opcua").expect("qualified built-in simulator")
    }

    fn validate(&self, points: &[SimulatorDataPoint]) -> Result<(), String> {
        for point in points {
            if point.options.keys().any(|key| key != "bad_every")
                || point.options.get("bad_every").is_some_and(|value| !matches!(value, DataValue::Unsigned(_)))
            {
                return Err("OPC UA point options support only unsigned bad_every".into());
            }
            let space = self.node_manager.address_space().read();
            let node_id = self.node_id(point);
            if !matches!(space.find(&node_id), Some(NodeType::Variable(_))) {
                return Err(format!("OPC UA node is unavailable: {}", point.target));
            }
        }
        Ok(())
    }

    fn apply<'a>(&'a self, point: &'a SimulatorDataPoint, value: DataValue) -> TargetFuture<'a, DataValue, ApplyFailure> {
        Box::pin(async move {
            let variant = crate::value::to_variant(value.clone(), Some(&point.data_type))
                .map_err(|error| ApplyFailure::Rejected(error.to_string()))?;
            let sequence = {
                let mut counts = self.updates.lock().map_err(|_| ApplyFailure::Rejected("Update counter unavailable".into()))?;
                let count = counts.entry(point.id.clone()).or_default();
                *count = count.saturating_add(1);
                *count
            };
            let bad_every = match point.options.get("bad_every") {
                Some(DataValue::Unsigned(value)) => *value,
                None => 0,
                _ => return Err(ApplyFailure::Rejected("bad_every must be an unsigned integer".into())),
            };
            let now = DateTime::now();
            self.node_manager.set_value(
                &self.subscriptions,
                &self.node_id(point),
                None,
                opcua::types::DataValue {
                    value: Some(variant),
                    status: Some(if bad_every > 0 && sequence.is_multiple_of(bad_every) { StatusCode::BadNoCommunication } else { StatusCode::Good }),
                    source_timestamp: Some(now),
                    server_timestamp: Some(now),
                    ..Default::default()
                },
            ).map_err(|error| ApplyFailure::Rejected(error.to_string()))?;
            Ok(value)
        })
    }

    fn read<'a>(&'a self, point: &'a SimulatorDataPoint) -> TargetFuture<'a, Option<SimulationObservation>> {
        Box::pin(async move {
            let space = self.node_manager.address_space().read();
            let node_id = self.node_id(point);
            let Some(NodeType::Variable(variable)) = space.find(&node_id) else {
                return Err("OPC UA node is unavailable".into());
            };
            let data_value = variable.value(TimestampsToReturn::Both, &NumericRange::None, &DataEncoding::Binary, 0.0);
            let quality = format!("{:?}", data_value.status());
            let source_unix_ms = data_value.source_timestamp.map(|time| time.as_chrono().timestamp_millis());
            let server_unix_ms = data_value.server_timestamp.map(|time| time.as_chrono().timestamp_millis());
            let Some(value) = data_value.value else { return Ok(None); };
            let native = SimulationNativeMetadata {
                quality: Some(quality),
                source_unix_ms,
                server_unix_ms,
            };
            Ok(Some(SimulationObservation { value: crate::value::from_variant(value), native: Some(native) }))
        })
    }
}

fn add_simulator_nodes(
    namespace: u16,
    node_manager: &SimpleNodeManager,
    points: &[SimulatorDataPoint],
) -> Result<(), OpcUaSimulatorStartError> {
    let address_space = node_manager.address_space();
    let mut address_space = address_space.write();
    let folder = NodeId::new(namespace, "rustman");
    address_space.add_folder(
        &folder,
        "Rustman",
        "Rustman simulator values",
        &NodeId::objects_folder_id(),
    );
    let mut node_ids = std::collections::BTreeSet::new();
    for point in points {
        let node_id = profile_node_id(&point.target);
        if !node_ids.insert(node_id.clone()) {
            return Err(OpcUaSimulatorStartError::Build(format!(
                "duplicate OPC UA node id '{node_id}'"
            )));
        }
        let data_type = profile_data_type(&point.data_type)?;
        let value = crate::value::to_variant(point.value.clone(), Some(&point.data_type))
            .map_err(|error| OpcUaSimulatorStartError::Build(error.to_string()))?;
        let builder = VariableBuilder::new(
            &NodeId::new(namespace, node_id),
            point.name.clone(),
            point.name.clone(),
        )
        .data_type(data_type)
        .value(value)
        .organized_by(&folder);
        if point.access == SimulatorPointAccess::ReadWrite {
            builder.writable().insert(&mut *address_space);
        } else {
            builder.insert(&mut *address_space);
        }
    }
    Ok(())
}

fn default_points() -> Vec<SimulatorDataPoint> {
    [
        (
            "temperature",
            "Temperature",
            "double",
            DataValue::Float(21.5),
        ),
        ("pressure", "Pressure", "double", DataValue::Float(101.3)),
        ("counter", "Counter", "uint64", DataValue::Unsigned(0)),
        ("enabled", "Enabled", "bool", DataValue::Boolean(true)),
        (
            "message",
            "Message",
            "string",
            DataValue::Text("Rustman OPC UA simulator".into()),
        ),
    ]
    .into_iter()
    .map(|(id, name, data_type, value)| {
        SimulatorDataPoint::new(
            id,
            "server",
            name,
            id,
            data_type,
            value,
            SimulatorPointAccess::ReadWrite,
        )
    })
    .collect()
}

fn profile_node_id(target: &str) -> String {
    target.trim().rsplit_once(";s=").map_or_else(
        || target.trim().to_string(),
        |(_, id)| id.trim().to_string(),
    )
}

fn profile_data_type(data_type: &str) -> Result<DataTypeId, OpcUaSimulatorStartError> {
    match data_type.trim().to_ascii_lowercase().as_str() {
        "bool" | "boolean" => Ok(DataTypeId::Boolean),
        "sbyte" | "i8" => Ok(DataTypeId::SByte),
        "byte" | "u8" => Ok(DataTypeId::Byte),
        "int16" | "i16" => Ok(DataTypeId::Int16),
        "uint16" | "u16" => Ok(DataTypeId::UInt16),
        "int32" | "i32" => Ok(DataTypeId::Int32),
        "uint32" | "u32" => Ok(DataTypeId::UInt32),
        "int64" | "i64" => Ok(DataTypeId::Int64),
        "uint64" | "u64" => Ok(DataTypeId::UInt64),
        "float" | "f32" => Ok(DataTypeId::Float),
        "double" | "f64" => Ok(DataTypeId::Double),
        "string" | "text" => Ok(DataTypeId::String),
        "bytes" | "byte_string" | "bytestring" => Ok(DataTypeId::ByteString),
        other => Err(OpcUaSimulatorStartError::Build(format!(
            "unsupported OPC UA simulator data type '{other}'"
        ))),
    }
}

fn normalize_path(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() {
        "/".into()
    } else if path.starts_with('/') {
        path.into()
    } else {
        format!("/{path}")
    }
}
