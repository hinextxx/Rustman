# NATS Core Workspace Boundary

## Transport

The network adapter uses unchanged async-nats 0.50.0 through its public APIs.
The transport-independent port is `rustman_protocol_api::nats`; callers receive
typed outcomes, subscription handles, bounded messages and a latest-state channel,
never an upstream Client. No broker, admin endpoint or third-party patch is added.

Each connection owns a dedicated current-thread Tokio runtime on an owned thread.
The upstream reconnect-selection callback admits initial connection only and
suspends later selections. Closing destroys that runtime, cancelling detached
upstream tasks, before publishing Closed. This recipe must not move onto the
shared GUI runtime. A global 16-session permit is released after destruction.
Drop requests cleanup; explicit close waits for acknowledgement and reports a
cleanup failure rather than assuming success. No live handle is serializable.

Admission and retention limits:

- Explicit `nats://IP:port`, 100-30000 ms deadline, no inline credentials, paths,
  query or fragment. IP literals avoid uncancellable system DNS work during this
  initial runtime-lifecycle qualification. Scoped TLS/authentication is described
  below; DNS remains disabled.
- One active operation and one pending command per connection. Queue overflow
  rejects immediately. Cancelling an admitted operation closes its session and
  discards pending commands; uncertain publishes/requests are never replayed.
- Eight subscriptions, eight upstream messages per subscription and 32 retained
  application messages. Slow consumers close with a visible error rather than
  silently claiming complete delivery. Callbacks do not claim an exact drop count.
- 64 KiB payload, 32 header values and 8 KiB header storage per retained message.
  Publish admission also includes framing in the server-advertised payload limit.
  These are owned retention limits, not proof of hostile-peer decoder allocation
  limits. Experimental support assumes an explicitly selected trusted peer.
- Subject/token/wildcard admission happens before upstream enqueue. Headers and
  exact binary payloads are retained; duplicate header values are not flattened.
- Every subscription has an exact process-local session identity and increasing
  generation. An old handle cannot unsubscribe a replacement with the same row
  ID, including on another connection whose local generation happens to match.
  Buffered messages carry that same handle so the application can reject stale
  generations after removal. Identities are not persisted and never wrap.

Published means the Core command was flushed, not durable storage or subscriber
processing. Request replies, no responders, timeout, cancellation and transport
failure are distinct. Replies are never automatically published. No automatic
resubscribe, topology creation, drain-on-exit or resend is implied.

## Application and desktop

The saved definition now carries endpoint, timeout, subscription definitions,
ordered enabled headers and the publish/request draft. Raw Text/JSON/Hex authoring
input is preserved even while incomplete; execution validates exact bytes after
template expansion. The existing Turso request repository is the only persistence
path. Runtime identity, connected state and subscription handles are not saved.

The application service tracks admitted connects independently of their callers,
owns cleanup leases and fences terminal shutdown. A dropped GUI connect future
cannot detach an untracked connection. Live subscriptions use exact handles;
inbox admission serializes with subscribe/unsubscribe acknowledgement, and the GUI
checks the current handle again before retaining a message. The transcript retains
32 messages with visible eviction accounting. Publish and request results remain
distinct; a manually entered Reply is rejected for Request, never silently ignored.

Realtime now has a GPUI Kit NATS editor, shared saved-request tabs, bounded payload
authoring, header/subscription rows and read-only exact-byte message inspection.
Save, recovery updates and new draft creation have correlated acknowledgements.
Connection controls are frozen while live; subscription definitions can only be
removed after unsubscribe acknowledgement. Disconnect and host/workspace shutdown
await application cleanup. No implicit responder, reconnect, replay or subscription
restoration is added. Ctrl/Cmd-Enter publishes only after explicit Connect.

## TLS and authentication

`NatsConfig.security` carries non-serializable, resolved `NatsSecurity` material.
The secure endpoint is explicitly `tls://IP:port`; plaintext `nats://` cannot carry
any security configuration. A secure endpoint without an explicit matching trust
profile is rejected. NATS scopes are separate from HTTPS, MQTTS and raw TCP TLS,
including the exact host and port. DNS and inline URL credentials remain disabled.

The adapter reuses bounded PEM/PKCS#8 validation helpers and unchanged upstream
options. It builds a rustls-graviola client with only the selected CA roots, not
implicit OS trust. Anonymous TLS, token, username/password, NKey and optional mutual
TLS are supported independently. No insecure certificate switch is available.
Rustman credential buffers zeroize on drop and Debug is redacted; upstream APIs
also retain owned strings, so this is not a claim of whole-process secret erasure.
Invalid material fails before network work. Authentication rejection has its own
static error; upstream IO failures remain generic rather than inventing a precise
certificate diagnosis or leaking remote strings.

The original dedicated-runtime, no-reconnect/no-replay and acknowledged-close
ownership remains unchanged. The plaintext preparation path cannot supply security

## Credential scope

`NatsCredentials` owns at most 128 session-only credentials. Each reference binds
an identity, authentication method and canonical NATS TLS origin. Setting a new
value, clearing one/all entries or dropping the last credential owner revokes the
previous cancellation guard. Credentials and prepared material do not implement
serialization. The separate `NatsSecuritySelection` schema contains only local
TLS/credential references; invalidating it replaces the credential identity and
marks TLS unavailable rather than silently retaining imported authority.

`prepare_secure_connection` resolves the endpoint template, validates limits,
captures an exact credential reference and uses existing bounded TLS artifact
resolution. Revocation during awaited certificate IO invalidates preparation.
The opaque, non-cloneable `PreparedNatsConnection` carries both captured material
and its guard into `NatsService::connect_prepared`; consumers cannot extract one
without the other. The ordinary `connect` entry point rejects raw secure configs
so callers cannot bypass scoped application preparation. Credential invalidation
cancels pending handshakes and closes
retained sessions. New commands and received-message admission reject invalidated
authority. A command already admitted when revocation occurs can still have an
uncertain delivery outcome; it is never automatically replayed.

This slice remains independently callable. `NatsDefinition.security` now stores
only the TLS profile and credential references. The canonical origin is validated
on save; execution resolves the endpoint again and enforces its exact scope.
Capture/load, explicit Save and recovery preserve the selection, never credential
values or connected state. External exchange/import invalidates local TLS and
credential authority even when the export includes ordinary sensitive fields.

## JetStream Native Workspace and Operator Flow

Open Realtime / NATS and explicitly Connect.
Use the shared payload/header draft for **Publish with ACK**, supplying an existing
stream and optional message ID. A duplicate acknowledgement identifies broker
deduplication, not consumer processing or disk durability.

Choose an existing explicit-ACK pull consumer and **Fetch** 1-4 messages. The
bounded inspector supports Previous/Next, **Export payload** and **ACK selected**.
ACK applies only to the retained session/delivery identity, and consumes authority
even if confirmation is lost. Clear is local: it does not acknowledge messages.
No topology provisioning, automatic pull or publish replay is available.
