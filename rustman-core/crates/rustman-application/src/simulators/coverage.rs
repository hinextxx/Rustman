//! Product claims for embedded services, distinct from client capabilities.
use crate::simulator::SimulatorKind;

pub struct ServiceCoverage {
    pub supported: &'static str,
    pub limitations: &'static str,
    pub experimental: bool,
    pub manual_events: bool,
}

impl ServiceCoverage {
    pub fn description(&self) -> String {
        format!(
            "{}\n{}\n{}\nInternal loopback evidence only; not external-peer or full protocol certification.",
            if self.experimental {
                "Experimental service"
            } else {
                "Qualified basic service workflows"
            },
            self.supported,
            self.limitations,
        )
    }
}

pub fn service_coverage(kind: SimulatorKind) -> ServiceCoverage {
    use SimulatorKind::*;
    let (supported, limitations) = match kind {
        Http => (
            "Configurable HTTP/HTTPS routes, exact conditions, finite response sequences, delays, bounded request inspection and optional mTLS.",
            "No arbitrary handler scripts or production web-server claim. Body inspection is opt-in and bounded; response counters follow admission, not completion.",
        ),
        WebSocket => (
            "Frame echo, finite pushes and explicitly targeted text/binary manual events.",
            "Standalone fixture has no TLS. Manual event queue admission is not delivery acknowledgement; no persisted replay or application protocol engine.",
        ),
        Sse => (
            "Finite named events, optional authorization and explicitly targeted manual events.",
            "Standalone fixture has no TLS or persisted Last-Event-ID replay. Queue admission does not prove client receipt.",
        ),
        Graphql => (
            "Fixed queries, counter mutation, introspection, nullable error and finite tick subscriptions.",
            "Standalone fixture has no TLS. No arbitrary SDL/resolver scripts; independent OAuth fixtures cover protected GraphQL workflows.",
        ),
        SocketIo => (
            "Namespaces, event echo/ACK, binary attachments, handshake/namespace test credentials, TLS/mTLS and manual events.",
            "Manual events do not request application ACKs. A receiver disappearing during emission can leave partial publication; no automatic retry.",
        ),
        Mqtt => (
            "Embedded broker basics: publish/subscribe, retained values, will, credentials, TCP/WebSocket and TLS/mTLS.",
            "Pinned broker may forward at subscription QoS above publication QoS. Not a delivery-QoS conformance fixture, broker administration or production broker.",
        ),
        Tcp => (
            "Echo/fixed bytes, bounded delay, no response, close after first read and optional TLS/mTLS.",
            "Actions apply to read fragments, not application messages. Close is not guaranteed RST; no application-delivery or packet-fault claim.",
        ),
        Udp => (
            "Datagram echo/fixed bytes, bounded delay and no response with sender-address observations.",
            "No DTLS, delivery guarantee, application ACK, retransmission policy or TCP close-after-read action.",
        ),
        OAuth => (
            "Loopback test identity provider: client credentials, S256 PKCE, consent, rotating refresh, protected resources and optional TLS/mTLS.",
            "Development credentials only. Not an OpenID Connect identity provider or production authorization server; token/consent state is session-only.",
        ),
        Grpc => (
            "Built-in Echo/Watch/Collect/Chat, reflection, status/delay and TLS/mTLS; custom descriptor-based unary/server-streaming responses.",
            "No custom client-streaming/bidirectional response handlers, arbitrary successful trailers, gRPC-Web or proxy. Validate response types before applying.",
        ),
        Coap => (
            "Configurable UDP resources, bounded reads/writes and Observe. Saved text seeds are separate from binary/empty runtime values.",
            "No DTLS. Bodies are bounded to 64 KiB; Observe values to 1 KiB. Reset requests seed restoration rather than promising synchronous delivery.",
        ),
    };
    ServiceCoverage {
        supported,
        limitations,
        experimental: kind == Mqtt,
        manual_events: matches!(kind, WebSocket | Sse | SocketIo),
    }
}
