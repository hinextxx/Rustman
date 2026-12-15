# Realtime Security

MQTT TLS profiles use `mqtts://host[:port]` for raw MQTT TLS and the equivalent
`https://host[:port]` handshake scope for MQTT over WSS. The default MQTTS port
is 8883. Host, transport and port are confined independently; selecting a profile
for a plaintext connection fails rather than falling back. OAuth/HTTP credentials
are not MQTT CONNECT credentials.

Create a profile in Settings / TLS Certificates, then select it using TLS beside
the MQTT URL. Only profile IDs and certificate file references are saved. Save the
request to retain selection; reconnect to apply it. Missing/imported/disabled
profiles require an explicit replacement. Private keys are bounded, loaded only
for preparation and never embedded in the workspace or exchange document.

The existing rumqttc transport receives a Rustls client configuration with system
roots, optional private CA and optional matching client identity. No insecure
certificate bypass is provided. Terminal TLS, authentication and configuration
failures stop reconnect; transient I/O outages retain the existing reconnect
behavior. Diagnostics do not include URLs, credentials or provider response bodies.

MQTT username/password remain the existing saved request inputs, not a secret
vault. Session-only HTTP credentials must not be confused with these saved fields.

## Socket.IO

Security configures session-only API Key/OAuth handshake authentication and scoped
private-CA/mTLS, independently of the namespace credentials in Authorization.
Namespace authentication opens a bounded JSON editor; nonempty JSON overrides
that tab's legacy token payload. Blank preserves it. Templates use the request's
variables before environment values. Session tokens and HTTP headers are never
copied into namespace JSON. This authored JSON is saved locally; credential-free
exports remove it. Do not paste production credentials into saved content.

Socket.IO uses the same HTTPS scope for its HTTP/WSS upgrade. Proxies are rejected
rather than bypassed. Credentials are checked on handshake/retry; clear, replacement
and expiry terminate idle active connections. Namespace rejection, HTTP 4xx other
than 429, invalid configuration and TLS validation failures stop retry. Transient
I/O, 429 and server failures can reconnect; Stop remains explicit and bounded.
Provider bodies and raw transport diagnostics are not included in error messages.

## Managed Local Fixtures

Local Services / Network / MQTT offers TCP or WebSocket transport, optional test
username/password, server certificate/key file references and optional client CA.
Empty certificate fields retain plaintext; provide both certificate and key for
MQTTS/WSS. A client CA requires a trusted client identity. WebSocket uses `/mqtt`.
Create a client TLS profile scoped to the running listener: `mqtts://127.0.0.1:PORT`
for raw TLS, `https://127.0.0.1:PORT` for WSS. Ephemeral ports change on restart;
update the profile scope or choose an available fixed port deliberately.

rumqttd still handles CONNECT authentication, subscriptions, publish and QoS.
The pinned rumqttd TLS stack predates the project's Rustls provider; it stays
disabled. The supervised worker instead hosts a thin Rustls/Axum byte gateway
to its loopback-only broker. It does not parse MQTT frames or implement a broker.
Peer slots and frames are bounded; Stop kills/reaps the worker and its listeners.
Worker configuration travels over bounded stdin, not process arguments. This is
a development fixture, not production isolation from other local processes.

Local Services / Network / Socket.IO offers the same certificate references plus
independent `X-API-Key` handshake and namespace `{"token":"..."}` requirements.
Use the client Security dialog for handshake credentials and Namespace
authentication for JSON. Both root and configured namespaces enforce the token.
socketioxide owns Engine.IO/Socket.IO framing, echo and acknowledgements.

Use only test credentials in these fixture forms: they are intentionally saved
in the local GUI session. Debug/traffic logs redact them; private-key bytes are
not persisted. Credentials are not automatically copied into client requests.
Fixture profiles remain stopped after application restart. No certificate bypass,
custom cryptography, new broker or foreign TLS backend is introduced.
