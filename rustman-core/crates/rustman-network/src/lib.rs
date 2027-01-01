//! Rust protocol adapters isolated from the desktop GUI.
#[cfg(feature = "coap")]
pub mod coap;
#[cfg(feature = "nats")]
pub mod nats;
#[cfg(feature = "redis")]
pub mod redis;
#[cfg(feature = "grpc")]
pub mod grpc;
#[cfg(any(feature = "http", feature = "graphql", feature = "sse"))]
mod diagnostics;
#[cfg(feature = "graphql")]
mod graphql;
#[cfg(any(feature = "http", feature = "sse"))]
mod headers;
#[cfg(feature = "http")]
mod http;
#[cfg(any(feature = "http", feature = "graphql", feature = "sse", feature = "websocket", feature = "mqtt", feature = "socketio", feature = "grpc", feature = "tcp", feature = "nats", feature = "redis"))]
mod http_tls;
#[cfg(any(feature = "websocket", feature = "graphql"))]
mod websocket_security;
#[cfg(any(feature = "http", feature = "graphql", feature = "sse"))]
mod http_security;
#[cfg(feature = "http")]
pub use http_tls::{validate_http_tls, validate_tls_material};
#[cfg(feature = "mqtt")]
mod mqtt;
#[cfg(feature = "socketio")]
mod socketio;
#[cfg(feature = "sse")]
mod sse;
#[cfg(any(
    feature = "http",
    feature = "websocket",
    feature = "graphql",
    feature = "sse",
    feature = "socketio",
    feature = "mqtt",
    feature = "tcp",
    feature = "udp"
))]
mod state_events;
#[cfg(feature = "test-support")]
pub mod test_support;
#[cfg(feature = "websocket")]
mod websocket;
#[cfg(feature = "graphql")]
pub use graphql::GraphqlAdapter;
#[cfg(feature = "http")]
pub use http::{HttpAdapter, HttpCookieStore};
#[cfg(feature = "mqtt")]
pub use mqtt::MqttAdapter;
#[cfg(feature = "test-support")]
use rustman_protocol_api::*;
#[cfg(feature = "socketio")]
pub use socketio::SocketIoAdapter;
#[cfg(feature = "sse")]
pub use sse::SseAdapter;
#[cfg(feature = "websocket")]
pub use websocket::WebSocketAdapter;

/// Installs Rustman's no-C-toolchain rustls provider before a transport builds TLS state.
pub fn install_tls_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls_graviola::default_provider().install_default();
    }
}

#[cfg(any(feature = "tcp", feature = "udp"))]
mod sockets;
#[cfg(feature = "tcp")]
pub use sockets::TcpAdapter;
#[cfg(feature = "udp")]
pub use sockets::UdpAdapter;

#[cfg(feature = "http")]
mod oauth;
#[cfg(feature = "http")]
pub use oauth::OAuthClient;

#[cfg(feature = "serial")]
mod serial;
#[cfg(feature = "serial")]
pub use serial::SerialAdapter;
