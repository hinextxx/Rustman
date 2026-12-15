use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use bacnet_objects::analog::AnalogValueObject;
use bacnet_objects::binary::BinaryValueObject;
use bacnet_objects::database::ObjectDatabase;
use bacnet_objects::device::{DeviceConfig, DeviceObject};
use bacnet_objects::traits::BACnetObject;
use bacnet_objects::value_types::{CharacterStringValueObject, IntegerValueObject};
use bacnet_server::server::BACnetServer;
use bacnet_types::enums::PropertyIdentifier;
use bacnet_types::primitives::{ObjectIdentifier, PropertyValue};
use rustman_iot_api::{DataValue, ProtocolId, SimulatorDataPoint};
use rustman_iot_simulator::{SimulatorDescriptor, SimulatorError, SimulatorHandle};
use thiserror::Error;

const RUSTMAN_VENDOR_ID: u16 = 999;
mod simulation;

#[derive(Clone, Debug)]
pub struct BacnetIpSimulatorConfig {
    pub bind: SocketAddr,
    pub device_instance: u32,
    pub points: Vec<SimulatorDataPoint>,
}

impl Default for BacnetIpSimulatorConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:0".parse().expect("static socket address"),
            device_instance: 389_001,
            points: Vec::new(),
        }
    }
}

#[derive(Debug, Error)]
pub enum BacnetIpSimulatorStartError {
    #[error("BACnet/IP simulator currently requires an IPv4 bind address")]
    Ipv6Unsupported,
    #[error("failed to build BACnet/IP simulator objects: {0}")]
    Object(String),
    #[error("failed to start BACnet/IP simulator: {0}")]
    Start(String),
    #[error("BACnet/IP server returned an invalid local MAC address")]
    InvalidLocalMac,
}

pub struct BacnetIpSimulator {
    address: SocketAddr,
    handle: SimulatorHandle,
    target: std::sync::Arc<simulation::Target>,
}

impl BacnetIpSimulator {
    /// Starts a local BACnet/IP device with writable sample objects.
    ///
    /// # Errors
    ///
    /// Returns an error when objects cannot be created or the UDP socket cannot bind.
    pub async fn start(
        config: BacnetIpSimulatorConfig,
    ) -> Result<Self, BacnetIpSimulatorStartError> {
        let IpAddr::V4(interface) = config.bind.ip() else {
            return Err(BacnetIpSimulatorStartError::Ipv6Unsupported);
        };
        let database = simulator_database(config.device_instance, &config.points)?;
        let transport = crate::loopback_transport::SimulatorTransport::new(
            bacnet_transport::bip::BipTransport::new(interface, config.bind.port(), interface),
            interface.is_loopback(),
        );
        let mut server = BACnetServer::start(
            bacnet_server::server::ServerConfig { vendor_id: RUSTMAN_VENDOR_ID, ..Default::default() },
            database, transport,
        )
            .await
            .map_err(|error| BacnetIpSimulatorStartError::Start(error.to_string()))?;
        let address = socket_addr_from_mac(server.local_mac())?;
        let target = std::sync::Arc::new(simulation::Target {
            database: server.database().clone(),
            points: if config.points.is_empty() { default_points() } else { config.points },
        });
        let descriptor = SimulatorDescriptor {
            id: format!("bacnet-ip-{address}"),
            protocol: ProtocolId::BacnetIp,
            address,
        };
        let handle =
            SimulatorHandle::spawn_cancellable(descriptor, move |cancellation| async move {
                cancellation.cancelled().await;
                server
                    .stop()
                    .await
                    .map_err(|error| SimulatorError::Task(error.to_string()))
            });

        Ok(Self { address, handle, target })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn simulation_target(&self) -> std::sync::Arc<dyn rustman_iot_simulator::simulation::SimulationTarget> {
        self.target.clone()
    }

    pub fn points(&self) -> &[SimulatorDataPoint] { &self.target.points }

    /// Stops the local BACnet/IP server and waits for its task to finish.
    ///
    /// # Errors
    ///
    /// Returns an error when the simulator task fails.
    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        self.handle.shutdown().await
    }
}

fn simulator_database(
    device_instance: u32,
    configured_points: &[SimulatorDataPoint],
) -> Result<ObjectDatabase, BacnetIpSimulatorStartError> {
    let points = if configured_points.is_empty() {
        default_points()
    } else {
        configured_points
            .iter()
            .filter(|point| point.enabled)
            .cloned()
            .collect()
    };
    if points.is_empty() {
        return Err(object_error(
            "BACnet/IP simulator needs at least one enabled object",
        ));
    }
    let objects = points
        .iter()
        .map(profile_object)
        .collect::<Result<Vec<_>, _>>()?;
    let mut object_ids = vec![object_identifier(
        device_instance,
        bacnet_types::enums::ObjectType::DEVICE,
    )?];
    object_ids.extend(objects.iter().map(|object| object.object_identifier()));

    let mut device = DeviceObject::new(DeviceConfig {
        instance: device_instance,
        name: "Rustman BACnet Simulator".into(),
        vendor_name: "Rustman".into(),
        vendor_id: RUSTMAN_VENDOR_ID,
        model_name: "rustman-iot-sim".into(),
        firmware_revision: env!("CARGO_PKG_VERSION").into(),
        application_software_version: env!("CARGO_PKG_VERSION").into(),
        ..DeviceConfig::default()
    })
    .map_err(object_error)?;
    device.set_object_list(object_ids);

    let mut database = ObjectDatabase::new();
    database
        .add(Box::new(device) as Box<dyn BACnetObject>)
        .map_err(object_error)?;
    for object in objects {
        database.add(object).map_err(object_error)?;
    }
    Ok(database)
}

fn default_points() -> Vec<SimulatorDataPoint> {
    use rustman_iot_api::SimulatorPointAccess::ReadWrite;
    vec![
        SimulatorDataPoint::new(
            "temperature",
            "device",
            "Temperature",
            "analog-value:1/present-value",
            "real",
            DataValue::Float(21.5),
            ReadWrite,
        ),
        SimulatorDataPoint::new(
            "pressure",
            "device",
            "Pressure",
            "analog-value:2/present-value",
            "real",
            DataValue::Float(101.3),
            ReadWrite,
        ),
        SimulatorDataPoint::new(
            "enabled",
            "device",
            "Enabled",
            "binary-value:1/present-value",
            "bool",
            DataValue::Boolean(true),
            ReadWrite,
        ),
        SimulatorDataPoint::new(
            "counter",
            "device",
            "Counter",
            "integer-value:1/present-value",
            "int32",
            DataValue::Signed(0),
            ReadWrite,
        ),
        SimulatorDataPoint::new(
            "message",
            "device",
            "Message",
            "character-string-value:1/present-value",
            "string",
            DataValue::Text("Rustman BACnet/IP simulator".into()),
            ReadWrite,
        ),
    ]
}

fn profile_object(
    point: &SimulatorDataPoint,
) -> Result<Box<dyn BACnetObject>, BacnetIpSimulatorStartError> {
    let (object, property) = point.target.trim().split_once('/').ok_or_else(|| {
        object_error("BACnet object targets use object-type:instance/present-value")
    })?;
    if !property
        .trim()
        .replace('_', "-")
        .eq_ignore_ascii_case("present-value")
    {
        return Err(object_error(
            "BACnet simulator data points currently configure present-value",
        ));
    }
    let (object_type, instance) = object.rsplit_once(':').ok_or_else(|| {
        object_error("BACnet object targets use object-type:instance/present-value")
    })?;
    let instance = instance
        .trim()
        .parse::<u32>()
        .map_err(|_| object_error("BACnet object instance must be an unsigned integer"))?;
    match (
        object_type
            .trim()
            .replace('_', "-")
            .to_ascii_lowercase()
            .as_str(),
        &point.value,
    ) {
        ("analog-value", DataValue::Float(value)) => {
            crate::value::to_property_value(DataValue::Float(*value), Some("real")).map_err(object_error)?;
            let mut object =
                AnalogValueObject::new(instance, &point.name, 95).map_err(object_error)?;
            object.set_description(format!("Rustman simulator point {}", point.id));
            #[allow(clippy::cast_possible_truncation)]
            object.set_present_value(*value as f32);
            Ok(Box::new(object))
        }
        ("binary-value", DataValue::Boolean(value)) => {
            let mut object = BinaryValueObject::new(instance, &point.name).map_err(object_error)?;
            object
                .write_property(
                    PropertyIdentifier::PRESENT_VALUE,
                    None,
                    PropertyValue::Enumerated(u32::from(*value)),
                    Some(16),
                )
                .map_err(object_error)?;
            Ok(Box::new(object))
        }
        ("integer-value", DataValue::Signed(value)) => {
            let mut object =
                IntegerValueObject::new(instance, &point.name).map_err(object_error)?;
            let value = i32::try_from(*value).map_err(|_| {
                object_error("BACnet integer value must fit in a signed 32-bit field")
            })?;
            object
                .write_property(
                    PropertyIdentifier::PRESENT_VALUE,
                    None,
                    PropertyValue::Signed(value),
                    Some(16),
                )
                .map_err(object_error)?;
            Ok(Box::new(object))
        }
        ("character-string-value" | "characterstring-value", DataValue::Text(value)) => {
            let mut object =
                CharacterStringValueObject::new(instance, &point.name).map_err(object_error)?;
            object
                .write_property(
                    PropertyIdentifier::PRESENT_VALUE,
                    None,
                    PropertyValue::CharacterString(value.clone()),
                    Some(16),
                )
                .map_err(object_error)?;
            Ok(Box::new(object))
        }
        (object_type, _) => Err(object_error(format!(
            "unsupported BACnet simulator object or value for '{object_type}'"
        ))),
    }
}

fn object_identifier(
    instance: u32,
    object_type: bacnet_types::enums::ObjectType,
) -> Result<ObjectIdentifier, BacnetIpSimulatorStartError> {
    ObjectIdentifier::new_addressable(object_type, instance).map_err(object_error)
}

fn object_error(error: impl std::fmt::Display) -> BacnetIpSimulatorStartError {
    BacnetIpSimulatorStartError::Object(error.to_string())
}

fn socket_addr_from_mac(mac: &[u8]) -> Result<SocketAddr, BacnetIpSimulatorStartError> {
    let [a, b, c, d, port_high, port_low] = mac else {
        return Err(BacnetIpSimulatorStartError::InvalidLocalMac);
    };
    Ok(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(*a, *b, *c, *d)),
        u16::from_be_bytes([*port_high, *port_low]),
    ))
}
