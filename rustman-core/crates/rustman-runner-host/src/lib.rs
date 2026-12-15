//! Shared composition for desktop and headless finite workflows; no application policy.
use rustman_application::{
    environment::DynamicValues,
    grpc::GrpcService,
    http_execution::{HttpTransport, HttpTransportSession},
    preparation::PreparationOptions,
    runner::{HttpRunnerExecutor, MixedRunnerExecutor},
    script::ScriptExecutor,
};
use std::sync::Arc;
mod industrial;
mod raw;
use raw::RawTransport;

pub struct CookieHttpTransport(pub rustman_network::HttpCookieStore);
impl HttpTransport for CookieHttpTransport {
    fn open(&self) -> HttpTransportSession {
        let cookies = self.0.clone();
        let (commands, events) = rustman_protocol_runtime::spawn_protocol_runtime(vec![
            rustman_protocol_runtime::AdapterRegistration::of_factory(move || {
                rustman_network::HttpAdapter::with_cookie_store(cookies.clone())
            }),
        ]);
        HttpTransportSession {
            commands: Box::new(commands),
            events: Box::new(events),
        }
    }
}
pub fn grpc_service() -> GrpcService {
    GrpcService::new(rustman_network::grpc::GrpcClient::new(
        tokio::runtime::Handle::current(),
    ))
}
pub fn executor(
    grpc: GrpcService,
    scripts: Arc<dyn ScriptExecutor>,
    preparation: PreparationOptions,
) -> MixedRunnerExecutor {
    MixedRunnerExecutor {
        raw: rustman_application::runner::raw::RawRunner::new(Arc::new(RawTransport)),
        coap: rustman_application::runner::coap::CoapRunner::new(Arc::new(CoapFactory)),
        industrial: rustman_application::runner::industrial::IndustrialRunner::new(industrial_reads()),
        finite: rustman_application::runner::finite_streams::FiniteStreams::new(Arc::new(GraphqlTransport)),
        grpc,
        websocket: rustman_application::runner::websocket::WebSocketRunner::new(Arc::new(
            ScenarioTransport,
        )),
        socketio: rustman_application::runner::socketio::SocketIoRunner::new(Arc::new(SocketIoTransport)),
        mqtt: rustman_application::runner::mqtt::MqttRunner::new(Arc::new(MqttTransport)),
        streams: rustman_application::runner::scenario::streams::StreamRunner::new(Arc::new(StreamTransport)),
        http: HttpRunnerExecutor {
            scripts,
            preparation,
            transport: Arc::new(CookieHttpTransport(Default::default())),
            artifacts: Arc::new(rustman_infrastructure::artifact::TokioArtifactReader),
            dynamic: Arc::new(dynamic_values),
        },
    }
}

struct MqttTransport;
impl rustman_application::runner::mqtt::MqttScenarioTransport for MqttTransport {
    fn validate(
        &self,
        config: &rustman_application::protocol::ProtocolConfig,
        operation: &rustman_application::protocol::ProtocolOperation,
    ) -> Result<(), rustman_application::protocol::ProtocolError> {
        use rustman_application::protocol::ProtocolAdapter;
        let adapter = rustman_network::MqttAdapter::default();
        adapter.validate_config(config)?;
        adapter.validate_operation(operation)
    }

    fn open(&self) -> rustman_application::runner::mqtt::MqttScenarioSession {
        use rustman_protocol_runtime::{AdapterRegistration, RuntimeLimits};
        use std::num::NonZeroUsize;
        let (commands, events) = rustman_protocol_runtime::spawn_with_limits(
            vec![AdapterRegistration::of_factory(rustman_network::MqttAdapter::without_reconnect)],
            RuntimeLimits {
                sessions: NonZeroUsize::new(1).unwrap(),
                commands_per_session: NonZeroUsize::new(1).unwrap(),
                events: NonZeroUsize::new(8).unwrap(),
            },
        );
        rustman_application::runner::mqtt::MqttScenarioSession {
            commands: Arc::new(commands), events: Box::new(events),
        }
    }
}
pub fn dynamic_values() -> DynamicValues {
    let now = chrono::Local::now();
    DynamicValues {
        now: now.to_rfc3339(),
        timestamp: now.timestamp_millis().to_string(),
        uuid_v4: uuid::Uuid::new_v4().to_string(),
        uuid_v7: uuid::Uuid::now_v7().to_string(),
    }
}

/// Each workflow owns its manager; interactive Local Services are never shared.
pub fn local_fixtures() -> rustman_application::simulators::LocalSimulators {
    rustman_infrastructure::simulator::assemble_local_simulators(
        std::num::NonZeroUsize::new(4).unwrap(),
    )
    .0
}

struct ScenarioTransport;
impl rustman_application::runner::websocket::WebSocketScenarioTransport for ScenarioTransport {
    fn open(&self) -> rustman_application::runner::websocket::WebSocketScenarioSession {
        use rustman_protocol_runtime::{AdapterRegistration, RuntimeLimits};
        use std::num::NonZeroUsize;
        let (commands, events) = rustman_protocol_runtime::spawn_with_limits(
            vec![AdapterRegistration::of::<rustman_network::WebSocketAdapter>()],
            RuntimeLimits {
                sessions: NonZeroUsize::new(1).unwrap(),
                commands_per_session: NonZeroUsize::new(1).unwrap(),
                events: NonZeroUsize::new(8).unwrap(),
            },
        );
        rustman_application::runner::websocket::WebSocketScenarioSession {
            commands: Arc::new(commands),
            events: Box::new(events),
        }
    }
}

struct StreamTransport;
impl rustman_application::runner::scenario::streams::StreamTransport for StreamTransport {
    fn validate(&self,config:&rustman_application::protocol::ProtocolConfig)->Result<(),rustman_application::protocol::ProtocolError> {
        use rustman_application::protocol::ProtocolAdapter;
        rustman_network::SseAdapter::without_reconnect().validate_config(config)
    }
    fn open(&self)->rustman_application::runner::scenario::streams::StreamSession {
        use rustman_protocol_runtime::{AdapterRegistration,RuntimeLimits};
        use std::num::NonZeroUsize;
        let (commands,events)=rustman_protocol_runtime::spawn_with_limits(vec![AdapterRegistration::of_factory(rustman_network::SseAdapter::without_reconnect)],RuntimeLimits {sessions:NonZeroUsize::new(1).unwrap(),commands_per_session:NonZeroUsize::new(1).unwrap(),events:NonZeroUsize::new(8).unwrap()});
        rustman_application::runner::scenario::streams::StreamSession {commands:Arc::new(commands),events:Box::new(events)}
    }
}

struct SocketIoTransport;
impl rustman_application::runner::socketio::SocketIoTransport for SocketIoTransport {
    fn validate(&self,config:&rustman_application::protocol::ProtocolConfig,operation:&rustman_application::protocol::ProtocolOperation)->Result<(),rustman_application::protocol::ProtocolError> {
        use rustman_application::protocol::ProtocolAdapter;
        let adapter=rustman_network::SocketIoAdapter::without_reconnect();
        adapter.validate_config(config)?;adapter.validate_operation(operation)
    }
    fn open(&self)->rustman_application::runner::scenario::streams::StreamSession {
        use rustman_protocol_runtime::{AdapterRegistration,RuntimeLimits};
        use std::num::NonZeroUsize;
        let (commands,events)=rustman_protocol_runtime::spawn_with_limits(vec![AdapterRegistration::of_factory(rustman_network::SocketIoAdapter::without_reconnect)],RuntimeLimits {sessions:NonZeroUsize::new(1).unwrap(),commands_per_session:NonZeroUsize::new(1).unwrap(),events:NonZeroUsize::new(8).unwrap()});
        rustman_application::runner::scenario::streams::StreamSession {commands:Arc::new(commands),events:Box::new(events)}
    }
}

struct GraphqlTransport;
impl rustman_application::runner::finite_streams::GraphqlTransport for GraphqlTransport {
    fn validate(&self, config: &rustman_application::protocol::ProtocolConfig) -> Result<(),rustman_application::protocol::ProtocolError> {
        use rustman_application::protocol::ProtocolAdapter;
        rustman_network::GraphqlAdapter::without_introspection().validate_config(config)
    }
    fn open(&self) -> rustman_application::runner::scenario::streams::StreamSession {
        use rustman_protocol_runtime::{AdapterRegistration, RuntimeLimits};
        use std::num::NonZeroUsize;
        let (commands,events)=rustman_protocol_runtime::spawn_with_limits(vec![AdapterRegistration::of_factory(rustman_network::GraphqlAdapter::without_introspection)],RuntimeLimits {sessions:NonZeroUsize::new(1).unwrap(),commands_per_session:NonZeroUsize::new(1).unwrap(),events:NonZeroUsize::new(8).unwrap()});
        rustman_application::runner::scenario::streams::StreamSession {commands:Arc::new(commands),events:Box::new(events)}
    }
}

/// Independent finite industrial port; never shares an interactive client session.
pub fn industrial_reads() -> Arc<dyn rustman_application::runner::industrial::IndustrialReadPort> {
    Arc::new(industrial::IndustrialBridge::default())
}

struct CoapFactory;
impl rustman_application::runner::coap::CoapFactory for CoapFactory {
    fn open(&self) -> rustman_application::coap::CoapService {
        rustman_application::coap::CoapService::new(rustman_network::coap::CoapClient::new(tokio::runtime::Handle::current()))
    }
}
