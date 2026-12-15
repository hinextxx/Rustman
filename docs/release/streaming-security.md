# Secure Streaming Connections

WebSocket and GraphQL subscriptions reuse application-prepared session credentials
and exact-origin certificate profiles. Tungstenite, Rustls and graphql-ws-client
own TLS, framing, handshake and subscription protocol behavior.

## Configuration

- WebSocket: create/select a native WS request, then open Security beside Connect.
  Configure session API Key/OAuth and a resource TLS profile. Save retains policy,
  not API key values, client secrets or tokens. Legacy headers/auth remain usable;
  session authentication takes precedence.
- GraphQL: use the existing Security action for queries and subscriptions.
  Subscription initialization opens a separate native JSON editor. Only this JSON
  is sent as `connection_init.payload`; HTTP headers and session tokens are never
  implicitly copied into it. Blank input means an empty object. Templates resolve
  from request/environment variables at execution; input is bounded to 16 KiB.
- Initialization JSON is user content saved with the request, not a credential
  vault. Avoid literal production secrets. Credential-free native exports remove
  this entire field. HTTP queries do not parse or require subscription input.
- WSS uses the corresponding HTTPS origin for certificate and OAuth scope:
  `wss://host:port/path` maps to `https://host:port`, preserving host, port and TLS.
  A different port, host or a plaintext downgrade cannot reuse that OAuth token
  or client certificate. Token-endpoint TLS remains independent.

## Lifecycle and Limits

Clear, replacement, reauthorization and expiry invalidate captured credential
leases. Idle SSE/WebSocket/subscription tasks stop without waiting for another
message. The transport is dropped even if UI event delivery is backpressured.
Reconnect and token acquisition/refresh are explicit; no hidden token refresh.
Stale prepared handshakes fail closed. Signals/deadlines are runtime-only.

WebSocket and GraphQL subscription proxies remain unsupported and are rejected
before dialing. No insecure TLS bypass or redirect credential forwarding is added.
Handshake and GraphQL acknowledgement waits are bounded; operation timeout does
not limit a successfully established subscription's lifetime. General arbitrary
provider-specific token injection into initialization JSON is not automated.

Local services are development fixtures, not production identity providers or
enterprise interoperability certification.

## Managed Secure Fixtures

Local Services / Network / OAuth now accepts optional server certificate/key and
client CA files, using the existing Rustls server configuration. Certificate/key
settings enable HTTPS and WSS on one loopback listener. A client CA requires mTLS
for every route, including the token endpoint. Configure token/resource profiles
independently on the client. Production secrets do not belong in these profiles.

The protected WebSocket endpoint echoes frames; GraphQL supports introspection,
queries, mutations and finite tick subscriptions. Both require the test API key or
an OAuth access token at the HTTP handshake. Optional Subscription tenant requires
`{"tenant":"configured-value"}` in initialization JSON; blank disables that check.
Endpoint Use opens the matching client, not a separate protocol implementation.

Reset invalidates token/code stores for subsequent requests/handshakes. It does
not retrospectively reauthenticate established server-side WebSocket sessions;
client credential expiry/clear and service Stop terminate active client streams.
