# Network Service Configuration

Local Services > Network now uses protocol-specific forms backed by validated simulator
contracts. The GUI stores editable strings, including unfinished numeric edits, in the
Turso-backed GUI session. Starting a service converts those strings to a typed profile,
validates it again at the simulator boundary, then starts the existing Rust implementation.
Running or pending profiles cannot be edited. Reset uses the running profile rather than
unapplied form contents. HTTP custom routes and Industrial profiles are unchanged.

| Service | Configuration | Implementation |
| --- | --- | --- |
| WebSocket | Push message, count (1-100), interval (10-10000 ms) | Axum/tungstenite; echo remains available separately |
| SSE | Event name, message, count, interval, optional required Authorization header | Axum SSE; authenticated reconnects and Last-Event-ID resume |
| GraphQL | Default greeting name, initial signed counter, tick count and interval | async-graphql; queries, mutations, introspection and subscriptions |
| Socket.IO | Namespace, echo/ack events, optional API-key handshake and namespace token, TLS/mTLS file references | socketioxide; HTTPS/WSS with existing Rustls serving |
| MQTT | Connections (1-1024), payload (1-4194304 bytes), inflight (1-1024), TCP/WebSocket transport, test username/password, TLS/mTLS files | Supervised rumqttd worker; MQTT 3.1.1 over MQTT/MQTTS/WS/WSS |

Messages are limited to 4096 bytes. Event names are bounded and cannot contain control
characters. Socket.IO lifecycle names are reserved, and acknowledgement handlers cannot
shadow echo handlers. Network exposure still requires the existing explicit allow switch.
These are local test fixtures, not production servers or security boundaries.

## Client Network Options

- TCP/UDP Variables opens transactional native key/value rows. Advanced JSON is optional;
  invalid JSON cannot replace the current rows. Apply updates the captured request only.
- SSE Settings opens Headers and None/Basic/Bearer authentication. Enabled request
  variables override environment values. Generated Authorization overrides a manual row;
  disabled rows and unused credential fields are not resolved. The local SSE fixture accepts
  an optional exact `Basic ...` or `Bearer ...` header for testing. Unauthorized streams stop
  with visible feedback; credentials are reused on automatic stream reconnect.
- Settings > HTTP Proxies stores separate endpoints for HTTP and HTTPS destinations.
  Supported endpoints are HTTP(S) URLs; HTTPS destinations use CONNECT. Enable
  Use configured proxy in each REST request to opt in. Missing scheme-specific settings
  fail explicitly, while direct requests ignore the proxy configuration. Applying blank
  endpoints stores an explicit disabled override. Until an override is saved, the existing
  `RUSTMAN_HTTP_PROXY` / `RUSTMAN_HTTPS_PROXY` startup defaults remain available.
- GraphQL execution options set the query/mutation/schema HTTP deadline from 100 to
  300000 milliseconds (default 30000). This is not a subscription lifetime limit.
  Change options while disconnected, then Save the request. Invalid input stays in the
  dialog and does not overwrite the previous setting.

Workspace proxy settings persist on Apply; request options follow the existing Save and
draft-recovery behavior. Credentials in request fields or proxy URLs remain local saved
input, not a secret vault. Debug/error messages for the new settings redact their values.

The SSE and Socket.IO endpoint Use actions load the running service's event name so the
client does not silently use a mismatched filter/event. Profile drafts never start listeners
on application restart.

HTTP and WebSocket endpoint actions select the target request and update its URL in one
controller intent, so the GUI cannot hydrate an intermediate snapshot with an old URL.
Existing sessions that predate protocol fields retain the exact storage roundtrip contract;
empty configuration maps are omitted rather than weakening storage validation.

Secure realtime fixture configuration and trust scopes are documented in `realtime-security.md`.
Test credentials are intentionally saved in fixture profiles; private keys stay in local PEM files.
