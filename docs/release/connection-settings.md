# Alpha Connection Settings

See the [current capability inventory](../capabilities.md) for implementation and
verification status. This matrix describes the current native adapters and exposed GUI controls, not
full Hoppscotch parity. Defaults are intentionally conservative. Independent services
provide deterministic test fixtures, not production servers.

| Client | Timing and cancellation | TLS and authentication | Current limitations |
| --- | --- | --- | --- |
| HTTP | Editable request timeout (30 s default); explicit Cancel; configurable redirects | Rustls validation by default; private-CA/mTLS profiles (REST/Runner); explicit per-request insecure options without a profile; request authorization and headers | Workspace HTTP/HTTPS proxy editor with per-request opt-in; an unconfigured proxy fails before execution. Cookies are shared only for the application session. |
| GraphQL | Editable HTTP operation timeout (100-300000 ms; 30 s default); subscription cancellation | Strict Rustls; headers, session API Key/OAuth, scoped private-CA/mTLS and explicit proxy | Subscriptions support scoped TLS/session auth and independent initialization JSON, but reject proxies; operation timeout bounds handshake/acknowledgement, not subscription lifetime |
| WebSocket | Bounded handshake; explicit Disconnect | Strict Rustls; subprotocols, headers, session API Key/OAuth and scoped private-CA/mTLS | Certificate bypass and proxies are explicitly rejected; WSS uses the equivalent HTTPS certificate/OAuth origin |
| SSE | Reconnect policy defaults to 3 s until stopped; bounded disconnect | Strict Rustls; headers, None/Basic/Bearer, session API Key/OAuth, scoped private-CA/mTLS and explicit proxy | Event-name filter; idle credential expiry/clear stops the connection; credentials checked before reconnect; unauthorized streams stop instead of retrying indefinitely |
| Socket.IO | 15 s connect; 1 s reconnect delay; 5 s GUI acknowledgement timeout; bounded disconnect | Scoped private-CA/mTLS; independent handshake authentication and namespace JSON; path/event configuration | No general proxy or insecure TLS controls |
| MQTT | Editable keepalive; 1 s reconnect delay; bounded disconnect | Rustls for TLS endpoints; username/password, client ID and last will | Not a production broker administration tool; the bundled broker supports optional test credentials, MQTTS/WSS and mTLS |
| TCP | Editable connect/write timeout (5 s default); connect/send cancellation; switch-request disconnect | Raw TCP or scoped private-CA/mTLS through the shared Security controls; application payload can contain authentication bytes | Raw stream fragments and bounded presentation framing are not application-delivery acknowledgements. Multiple native saved requests, one active TCP socket. |
| UDP | Editable send timeout; explicit local bind/listen/stop; switch-request stop | Connectionless raw datagrams | No delivery acknowledgement, broadcast or multicast controls. Multiple native saved requests, one active UDP socket. |
| NATS | Explicit Connect/Disconnect and bounded operations; no automatic reconnect or republish | Trusted literal-IP plaintext, or explicit local TLS/mTLS profile with session-only token/user-password/NKey credentials | Saved definitions contain references, not session secrets. External import invalidates security authority. Limited JetStream requires existing resources; no operator/JWT or DNS. See [NATS scope](../design/nats-core-workspace.md). |
| Redis | Explicit reads, separate subscriptions, publications and reviewed SET. Timeout 100–30000 ms | Literal IP with explicit CA for TLS. Optional client identity and session-only ACL credentials. Plaintext permits anonymous access only. | Database 0–15. PubSub crosses databases. Cancellation cannot undo a possible publication or write. No automatic replay, cluster or command console. See [Redis scope](../design/redis-debugging.md). |
| SNMP | Explicit bounded GET/GETNEXT/GETBULK/Walk; opt-in polling and Stop/Cancel | Experimental plaintext v2c/UDP with session-only community | No v3, SET or MIB names. Agent and Trap/Inform workspaces have independent definitions; see [SNMP workflows](../snmp-workflows.md). |

HTTP responses and WebSocket messages are bounded to 16 MiB in the application
preparation path. HTTP artifacts are bounded to 32 MiB per file and 64 MiB for a
multipart request. Server errors retain their response status and body for inspection.
Timeouts, cancellation, invalid URLs, and absent proxy configuration are distinct
outcomes; they must not leave Send permanently pending.

HTTP-derived transport diagnostics omit request URLs, which can contain credentials
or query tokens. SSE parser diagnostics do not echo malformed server input. This is
not a promise to redact user-authored bodies, script output, protocol payloads, or
exports: those are deliberately inspectable, and may contain secrets. Review exports
before sharing them.

External proxies, private certificate authorities, enterprise authentication, and
production brokers are not certified by loopback acceptance.

## Custom HTTPS Trust

See [TLS certificate workflows](tls-certificates.md) for exact-origin profiles,
PEM file management, local HTTPS/mTLS services and deliberate v1 restrictions.

See [shared HTTP security and Local OAuth](shared-network-security.md) for current GraphQL/SSE controls and the managed development identity provider.

See [secure streaming](streaming-security.md) for WebSocket/subscription scope, initialization and lifecycle contracts.
