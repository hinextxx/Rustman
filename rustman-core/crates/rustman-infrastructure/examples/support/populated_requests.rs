//! Inert, non-default editor definitions; no peer is contacted by this fixture.
use rustman_application::domain::request::*;

pub fn rows() -> Vec<InputRow> {
    vec![
        InputRow {
            enabled: true,
            key: "active".into(),
            value: "{{value}}".into(),
        },
        InputRow {
            enabled: false,
            key: "inactive".into(),
            value: "preserve me".into(),
        },
    ]
}

pub fn protocols() -> Vec<(&'static str, ProtocolDefinition)> {
    let scripts = Scripts {
        before: Some("console.log('fixture before');".into()),
        after: Some("console.log('fixture after');".into()),
    };
    let policy = RequestPolicy {
        timeout_ms: 12345,
        follow_redirects: false,
        store_received_cookies: false,
        pretty_print_response: false,
        ..Default::default()
    };
    let auth = HeaderAuthorization {
        enabled: false,
        kind: HeaderAuthKind::Basic,
        username: "fixture-user".into(),
        password: SecretInput::Known("fixture-password-not-a-secret".into()),
        token: SecretInput::Known("inactive-fixture-token".into()),
    };
    let socket = SocketDraft {
        tls_profile: None,
        address: "127.0.0.1:{{port}}".into(),
        bind: "127.0.0.1:54321".into(),
        timeout_ms: "1234".into(),
        payload: "00 ff 80".into(),
        encoding: SocketEncoding::Hex,
    };
    let mut serial = SerialDraft {
        timeout_ms: 4321,
        payload: "00 ff 80".into(),
        encoding: SocketEncoding::Hex,
        ..Default::default()
    };
    serial.port.device = "/not-opened/fixture-serial".into();
    serial.port.baud_rate = 19200;
    serial.port.data_bits = 7;
    serial.port.parity = serial::Parity::Even;
    serial.port.stop_bits = 2;
    serial.port.flow_control = serial::FlowControl::Software;
    vec![
        (
            "HTTP",
            ProtocolDefinition::Http(HttpDefinition {
                method: HttpMethod::Patch,
                url: "http://127.0.0.1:9/{{path}}".into(),
                parameters: rows(),
                headers: rows(),
                body: HttpBody::Text {
                    content: "{\"large\":9007199254740993}".into(),
                    media_type: Some("application/json".into()),
                },
                auth: Authorization::Basic {
                    username: "fixture".into(),
                    password: "not-a-production-secret".into(),
                },
                scripts: scripts.clone(),
                policy: policy.clone(),
                ..Default::default()
            }),
        ),
        (
            "GraphQL",
            ProtocolDefinition::Graphql(GraphqlDefinition {
                url: "http://127.0.0.1:9/graphql".into(),
                query: "query Named { hello }".into(),
                variables: "{\"draft\":{{unfinished}}".into(),
                operation_name: "Named".into(),
                operation_timeout_ms: 12345,
                connection_init: "{\"tenant\":\"fixture\"}".into(),
                headers: rows(),
                auth,
                ..Default::default()
            }),
        ),
        (
            "gRPC",
            ProtocolDefinition::Grpc(GrpcDefinition {
                endpoint: "http://127.0.0.1:9".into(),
                method: "/fixture.Service/Call".into(),
                message: "{\"draft\":{{value}}}".into(),
                metadata: rows(),
                timeout_ms: 54321,
                ..Default::default()
            }),
        ),
        (
            "WebSocket",
            ProtocolDefinition::Websocket(WebSocketDefinition {
                url: "ws://127.0.0.1:9/socket".into(),
                parameters: rows(),
                headers: rows(),
                auth: Authorization::Bearer {
                    token: "fixture-token".into(),
                },
                scripts,
                policy,
                subprotocols: vec![
                    InputValue {
                        enabled: false,
                        value: "inactive".into(),
                    },
                    "fixture-v1".into(),
                ],
                payload: WebSocketPayload::Binary {
                    bytes: vec![0, 255, 128],
                },
                ..Default::default()
            }),
        ),
        (
            "SSE",
            ProtocolDefinition::Sse(SseDefinition {
                url: "http://127.0.0.1:9/events".into(),
                event_type: "fixture-event".into(),
                options: SseOptions {
                    headers: rows(),
                    ..Default::default()
                },
            }),
        ),
        (
            "Socket.IO",
            ProtocolDefinition::SocketIo(SocketIoDefinition {
                url: "http://127.0.0.1:9/fixture".into(),
                path: "/fixture.io".into(),
                event: "fixture-event".into(),
                message: "[\"one\",2]".into(),
                namespace_auth: "{\"tenant\":\"fixture\"}".into(),
                message_encoding: PayloadEncoding::Json,
                attachments: vec![BinaryAttachment {
                    name: "fixture.bin".into(),
                    bytes: vec![0, 255, 128],
                }],
                auth_enabled: false,
                auth_kind: SocketIoAuthKind::Bearer,
                auth_token: SecretInput::Known("inactive-fixture-token".into()),
                ..Default::default()
            }),
        ),
        (
            "MQTT",
            ProtocolDefinition::Mqtt(MqttDefinition {
                url: "mqtt://127.0.0.1:9".into(),
                client_id: "fixture-saved".into(),
                username: "fixture-user".into(),
                password: SecretInput::Known("fixture-password".into()),
                keep_alive: "17".into(),
                clean_session: false,
                last_will: MqttMessageInput {
                    topic: "fixture/will".into(),
                    message: "offline".into(),
                    qos: MqttQos::AtLeastOnce,
                    retain: true,
                },
                publish: MqttMessageInput {
                    topic: "fixture/topic".into(),
                    message: "00 ff".into(),
                    qos: MqttQos::ExactlyOnce,
                    retain: false,
                },
                publish_encoding: PayloadEncoding::Hex,
                subscriptions: vec![MqttSubscriptionInput {
                    topic: "fixture/+".into(),
                    qos: MqttQos::ExactlyOnce,
                }],
                ..Default::default()
            }),
        ),
        ("TCP", ProtocolDefinition::Tcp(socket.clone())),
        ("UDP", ProtocolDefinition::Udp(socket)),
        (
            "CoAP",
            ProtocolDefinition::Coap(CoapDefinition {
                url: "coap://127.0.0.1:9/fixture?part=1".into(),
                method: CoapMethod::Put,
                confirmable: false,
                payload: vec![0, 255, 128],
                payload_encoding: PayloadEncoding::Hex,
                content_format: Some(42),
                accept: Some(50),
                timeout_ms: 4321,
            }),
        ),
        ("Serial", ProtocolDefinition::Serial(serial)),
    ]
}
