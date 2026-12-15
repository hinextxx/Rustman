//! Transport contracts shared by application policy and concrete adapters.

mod adapter;
pub mod endpoint;
mod ports;
mod types;
pub use adapter::ProtocolAdapter;
pub use ports::{ProtocolCommandPort, ProtocolEventSource};
pub use types::*;
mod mqtt;
pub use mqtt::*;

mod sockets;
pub use sockets::*;

mod tls;
pub use tls::*;

pub mod oauth;
mod http_security;
pub use http_security::*;

pub mod grpc;
pub mod cookies;
pub mod coap;
pub mod nats;
pub mod redis;

mod serial;
pub use serial::*;
