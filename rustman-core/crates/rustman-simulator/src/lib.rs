//! Real local network services used by the product and loopback acceptance tests.

mod graphql;
mod http;
mod http_inspection;
mod http_tls;
mod manager;
mod mqtt;
mod process;
mod socketio;
mod sse;
mod telemetry;
mod websocket;
mod live_events;

pub use manager::SimulatorManager;

mod sockets;

/// Loopback development OAuth service and standalone fixture helper.
pub mod oauth_fixture;

/// Library-backed byte transports for the supervised MQTT broker.
pub mod mqtt_gateway;

mod grpc;
mod grpc_custom;
mod coap;
