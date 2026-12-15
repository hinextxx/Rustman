//! Shared action admission and presentation metadata; detailed adapter validation remains separate.
use crate::runner::RunProtocol;
use rustman_domain::scenario::{
    EventMatch, MqttReply, ScenarioSource, SocketIoReply, SseListen, StepAction,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Execute,
    Coap,
    Tcp,
    Udp,
    Serial,
    GrpcInput,
    IndustrialRead,
    ModbusWrite,
    OpcUaNotifications,
    WebsocketEcho,
    MqttPublish,
    MqttRoundTrip,
    MqttCommand,
    SocketIoAck,
    SocketIoEvent,
    GraphqlSubscription,
    GrpcStream,
    SseListen,
    AwaitEvent,
    CloseListener,
}
impl ActionKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Execute => "Execute",
            Self::Coap => "CoAP exchange",
            Self::Tcp => "TCP exchange",
            Self::Udp => "UDP exchange",
            Self::Serial => "Serial exchange",
            Self::GrpcInput => "gRPC input stream",
            Self::IndustrialRead => "Industrial read",
            Self::ModbusWrite => "Modbus write / readback",
            Self::OpcUaNotifications => "OPC UA notifications",
            Self::WebsocketEcho => "WebSocket echo",
            Self::MqttPublish => "MQTT Publish",
            Self::MqttRoundTrip => "MQTT Round Trip",
            Self::MqttCommand => "MQTT Command / Reply",
            Self::SocketIoAck => "Socket.IO ACK",
            Self::SocketIoEvent => "Socket.IO Event",
            Self::GraphqlSubscription => "GraphQL subscription",
            Self::GrpcStream => "gRPC server stream",
            Self::SseListen => "SSE Listen",
            Self::AwaitEvent => "Await event",
            Self::CloseListener => "Close listener",
        }
    }
    pub fn default_action(self) -> StepAction {
        action_value(self.label()).expect("every typed action has a default")
    }
    pub fn of(action: &StepAction) -> Self {
        match action {
            StepAction::Request => Self::Execute,
            StepAction::CoapExchange { .. } => Self::Coap,
            StepAction::TcpExchange { .. } => Self::Tcp,
            StepAction::UdpExchange => Self::Udp,
            StepAction::SerialExchange { .. } => Self::Serial,
            StepAction::GrpcInputStream { .. } => Self::GrpcInput,
            StepAction::IndustrialRead => Self::IndustrialRead,
            StepAction::ModbusWriteReadback { .. } => Self::ModbusWrite,
            StepAction::OpcUaNotifications { .. } => Self::OpcUaNotifications,
            StepAction::WebsocketEcho => Self::WebsocketEcho,
            StepAction::MqttPublish => Self::MqttPublish,
            StepAction::MqttRoundTrip => Self::MqttRoundTrip,
            StepAction::MqttCommand(_) => Self::MqttCommand,
            StepAction::SocketIoAck { .. } => Self::SocketIoAck,
            StepAction::SocketIoEvent(_) => Self::SocketIoEvent,
            StepAction::GraphqlSubscription { .. } => Self::GraphqlSubscription,
            StepAction::GrpcServerStream { .. } => Self::GrpcStream,
            StepAction::SseListen(_) => Self::SseListen,
            StepAction::AwaitEvent(_) => Self::AwaitEvent,
            StepAction::CloseListener { .. } => Self::CloseListener,
        }
    }
    pub fn from_label(label: &str) -> Option<Self> {
        action_value(label).as_ref().map(Self::of)
    }
}

pub fn available(protocol: RunProtocol, source: Option<&ScenarioSource>) -> &'static [ActionKind] {
    use ActionKind::*;
    match source {
        Some(ScenarioSource::PlcRead(_)) if protocol == RunProtocol::Industrial => {
            return &[IndustrialRead]
        }
        Some(ScenarioSource::OpcUa(_)) if protocol == RunProtocol::Industrial => {
            return &[IndustrialRead, OpcUaNotifications]
        }
        Some(ScenarioSource::ModbusRead(input)) if protocol == RunProtocol::Industrial => {
            if input.transport == rustman_domain::request::industrial::ModbusTransport::Rtu { return &[IndustrialRead]; }
            return &[IndustrialRead, ModbusWrite]
        }
        Some(
            ScenarioSource::PlcRead(_) | ScenarioSource::OpcUa(_) | ScenarioSource::ModbusRead(_),
        ) => return &[],
        _ => {}
    }
    match protocol {
        RunProtocol::Redis | RunProtocol::Nats => &[],
        RunProtocol::Http => &[Execute],
        RunProtocol::Graphql => &[Execute, GraphqlSubscription],
        RunProtocol::Grpc => &[Execute, GrpcStream, GrpcInput],
        RunProtocol::WebSocket => &[WebsocketEcho],
        RunProtocol::Mqtt => &[MqttPublish, MqttRoundTrip, MqttCommand],
        RunProtocol::SocketIo => &[SocketIoAck, SocketIoEvent],
        RunProtocol::Sse => &[SseListen, AwaitEvent, CloseListener],
        RunProtocol::Tcp => &[Tcp],
        RunProtocol::Udp => &[Udp],
        RunProtocol::Serial => &[Serial],
        RunProtocol::Coap => &[Coap],
        RunProtocol::Industrial => &[],
    }
}

pub fn validate(
    protocol: RunProtocol,
    source: &ScenarioSource,
    action: &StepAction,
) -> Result<(), &'static str> {
    if available(protocol, Some(source)).contains(&ActionKind::of(action)) {
        Ok(())
    } else {
        Err("Step action is unavailable for this input; choose a supported action")
    }
}

fn action_value(label: &str) -> Option<StepAction> {
    Some(match label {
        "OPC UA notifications" => StepAction::OpcUaNotifications { observations: 1 },
        "Serial exchange" => StepAction::SerialExchange {
            reply: rustman_domain::scenario::ReplyBoundary::Delimiter {
                bytes: vec![10],
                max_bytes: 65536,
            },
        },
        "gRPC input stream" => StepAction::GrpcInputStream {
            messages: vec![],
            responses: 1,
        },
        "TCP exchange" => StepAction::TcpExchange {
            reply: rustman_domain::scenario::ReplyBoundary::Delimiter {
                bytes: vec![10],
                max_bytes: 65536,
            },
        },
        "UDP exchange" => StepAction::UdpExchange,
        "CoAP exchange" => StepAction::CoapExchange {
            code: "2.05".into(),
        },
        "Modbus write / readback" => StepAction::ModbusWriteReadback {
            value: "[0]".into(),
        },
        "Industrial read" => StepAction::IndustrialRead,
        "GraphQL subscription" => StepAction::GraphqlSubscription { messages: 3 },
        "gRPC server stream" => StepAction::GrpcServerStream { messages: 3 },
        "SSE Listen" => StepAction::SseListen(SseListen {
            scope: "events".into(),
            lifetime_ms: 60000,
        }),
        "Await event" => StepAction::AwaitEvent(EventMatch {
            scope: "events".into(),
            pointer: "/correlation_id".into(),
            variable: "RUN_CORRELATION_ID".into(),
        }),
        "Close listener" => StepAction::CloseListener {
            scope: "events".into(),
        },
        "Socket.IO ACK" => StepAction::SocketIoAck { timeout_ms: 30000 },
        "Socket.IO Event" => StepAction::SocketIoEvent(SocketIoReply {
            event: String::new(),
            command_pointer: "/correlation_id".into(),
            reply_pointer: "/0/correlation_id".into(),
        }),
        "WebSocket echo" => StepAction::WebsocketEcho,
        "MQTT Publish" => StepAction::MqttPublish,
        "MQTT Round Trip" => StepAction::MqttRoundTrip,
        "MQTT Command / Reply" => StepAction::MqttCommand(MqttReply {
            topic: String::new(),
            command_pointer: "/correlation_id".into(),
            reply_pointer: "/correlation_id".into(),
        }),
        "Execute" => StepAction::Request,
        _ => return None,
    })
}
