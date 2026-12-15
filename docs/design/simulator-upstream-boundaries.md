# Simulator Upstream Boundaries

Inspected registry sources: `snap7-server 0.1.7`, `snap7-client 0.1.7`,
`rust-ethernet-ip 1.2.1`, `bacnet-server 0.10.1`. This is public-API/source
qualification, not a full protocol-conformance or latest-version claim.

## Frozen Migration Debt

- S7: `rustman-protocol-s7/src/server/**` is adapted from snap7-server, not an
  independently owned implementation. The published server depends on
  snap7-client; the inspected client unconditionally enables rustls `ring`.
  Its manifest cannot be changed to satisfy Rustman's pure-Rust requirement.
  Existing basic service support remains; new dynamics are deferred.
- EtherNet/IP: `rustman-protocol-ethernet-ip/src/simulator.rs` explicitly adapts
  upstream CIP simulator code. The pinned registry library exposes client APIs,
  not the simulator/tag-store public API needed here. Do not copy its example
  server or expand the adapted CIP implementation. New dynamics are deferred.
  Its static server also closes a connection on NOP. The unchanged 1.2.1 client
  sends NOP before an operation after more than 30 seconds idle, so that operation
  can fail with a reset; explicit reconnect restores reads without replaying a
  write. `rustman-protocol-ethernet-ip/examples/idle_session_qualification.rs`
  reproduces immediate read/write/readback, the real idle NOP, failure and explicit
  reconnect against the frozen service. This limitation does not invalidate the
  client against external peers supporting NOP, nor qualify the static server for
  long-idle sessions. No keep-alive suppression, automatic replay or codec patch
  is used as a workaround.
  Native negative-tag inspection also returned DINT zero for an unknown tag;
  the frozen lookup supplies that default rather than a missing-tag status.
  Do not use this service to qualify missing-tag rejection on an external PLC.

`scripts/rustman/check-simulator-boundaries.py` reproduces these source checks
against the cached unmodified releases and checks frozen implementation hashes.
The default invocation remains strict: missing candidate sources fail the check.
Routine development gates use `--frozen-only` to enforce all seven implementation
hashes without depending on rejected candidate libraries in a developer's Cargo
cache. This mode explicitly reports that upstream API qualification did not run;
it does not qualify replacements or change the deferred capabilities above.
Requalification requires an unchanged upstream route and real typed readback,
not merely updating the inventory. No issues or PRs are published by this work.

## Owned Integration Scope

- FINS/MC: retain existing Rustman simulator memory and existing value conversion;
  add a local model adapter, not frame parsing or a second protocol implementation.
- BACnet: `BACnetServer::database()` returns the public shared object database.
  Real loopback qualification now verifies analog/binary/integer generation and
  polling readback. Fixture writes occupy priority 16; priority 8 masks them until
  relinquished. Public database writes do not dispatch COV in 0.10.1, while a
  control network write does deliver COV to the same subscriber. Generated COV
  remains disabled. Reproducer: `rustman-protocol-bacnet/tests/simulation.rs`.
  Dynamic read-only value objects are rejected; no server access-policy claim is
  made for pre-existing static profiles with read-only metadata.
- DL/T 645: retain existing codec/BCD conversion and TCP/serial transports; replace
  read-time cycling with an explicit application-controlled local model target.

Only qualified capabilities enter the common catalog. The daemon checks catalog
equality against the concretely installed adapter before publishing readiness.

## Network Service Capability Scope

Client support does not imply equivalent server support. The application-owned
`simulators::coverage` catalog describes the actual embedded service subset and
drives the existing GUI information tooltip/manual-event action; it does not
implement a protocol. Current controls are independently exercised against actual
manager instances in the finite `service_control_coverage` example. A service
starting successfully is only control-plane evidence, not conformance evidence.

| Service | Useful verified basic workflows | Explicit limit |
| --- | --- | --- |
| HTTP | Routes, exact conditions, finite responses, delays, inspection, TLS/mTLS | No handler scripting; request-body capture is bounded and opt-in |
| WebSocket | Frame echo, finite pushes, targeted text/binary events | Standalone service has no TLS; queueing is not delivery ACK |
| SSE | Finite named/authenticated events and targeted events | No standalone TLS or persisted Last-Event-ID replay |
| GraphQL | Fixed schema, counter mutation, partial error/data, finite ticks | No arbitrary schema or resolvers; standalone TLS is unavailable |
| Socket.IO | Namespace echo/ACK, attachments, test auth, TLS/mTLS, manual events | Manual events do not request application ACK; racing publication can be partial |
| MQTT | Publish/subscribe, retained/will, auth, TCP/WS/TLS | Experimental: pinned rumqttd can raise delivered QoS above publication QoS |
| TCP | Echo/fixed/no-response/delay/close-after-read, TLS/mTLS | Read fragments are not messages; close is not guaranteed RST |
| UDP | Datagram echo/fixed/no-response/delay | No DTLS, retransmission or application-delivery guarantee |
| OAuth | Loopback client credentials/PKCE/refresh/consent, protected resources, TLS/mTLS | Development fixture only; not OpenID Connect or a production identity provider |
| gRPC | Built-in four call shapes, reflection, auth/TLS; custom unary/server stream | No custom client/bidirectional handlers, arbitrary successful trailers or gRPC-Web |
| CoAP | Configurable UDP resources, binary runtime writes, bounded Observe | No DTLS; 64 KiB bodies and 1 KiB observed values |

MQTT remains usable for separately observed basic workflows, but cannot serve as
a delivery-QoS conformance oracle. The retained `mqtt_lifecycle_qualification`
example reports this upstream behavior as `UNSUPPORTED`, not a passing QoS
negotiation claim. Process isolation only bounds lifetime and does not repair wire
semantics. No patch, metadata rewrite, replacement broker or published issue is
introduced. Industrial generated-COV and frozen S7/EtherNet/IP restrictions above
remain unchanged; do not infer those missing capabilities from client support.

Runtime observation counters count observed events, not delivered requests or
messages. Only HTTP, GraphQL, OAuth and CoAP expose mutable runtime reset scope;
all services expose separate observation clearing. Named profiles, runtime values
and observation windows are distinct.
