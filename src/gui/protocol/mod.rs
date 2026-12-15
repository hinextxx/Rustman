//! Presentation imports only. Concrete network services are assembled by the desktop host.
pub(crate) use rustman_application::protocol::endpoint::{
    endpoint_contains_template, validate_http_endpoint, validate_websocket_endpoint,
};
pub use rustman_application::protocol::{
    ConnectionState, GraphqlConnectionConfig, MqttConnectionConfig, MqttLastWillConfig, MqttQos,
    ProtocolCommand, ProtocolConfig, ProtocolEvent, ProtocolOperation, SessionId,
    SocketIoConnectionConfig,
};
pub use rustman_application::sessions::{NetworkSessionEvents, NetworkSessions};
