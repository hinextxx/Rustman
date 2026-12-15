# Rustman Core

Rustman Core is the independent application, persistence-port, import/export,
script, and network layer used by the Rustman desktop. It has no GUI dependency.
Business policy depends on typed ports; concrete transports,
storage processes, and views are assembled only by the desktop composition root.

## Packages

- `rustman-domain` owns UUID identities and persisted request, workspace,
  collection, environment, history, and recovery-draft types.
- `rustman-application` owns optimistic catalog mutations, request editing,
  explicit Save, recovery autosave, migration, preparation, execution admission,
  protocol sessions, import, export, and script orchestration.
- `rustman-protocol-api` defines transport-neutral configurations, operations,
  events, adapters, cancellation, and diagnostics.
- `rustman-protocol-runtime` runs bounded per-session workers and gives
  disconnect, cancellation, and shutdown priority over normal operations.
- `rustman-network` supplies pure-Rust HTTP, WebSocket, GraphQL, SSE, Socket.IO,
  and MQTT adapters using established crates.
- `rustman-import` parses cURL, Postman collections/environments, and OpenAPI.
- `rustman-script-api` and `rustman-script` define and execute the isolated Boa
  JavaScript worker protocol.
- `rustman-infrastructure` implements Turso, local artifact, script-worker, and
  environment-configured proxy adapters.

## Desktop Adoption

The repository-root `rustman` package is the shipping composition root. It
constructs `NativeGuiController`, native repositories, protocol adapters, and
the isolated services around the shared GPUI views.

The native desktop uses stable UUIDs in view snapshots. Collection, request,
environment, history, tab, import/export, HTTP, WebSocket, GraphQL, SSE,
Socket.IO, MQTT, and industrial actions use Rustman application ports and native
storage exclusively.

## Persistence

`rustman-storaged` is the single owner of the Turso database. The desktop talks
to it through a bounded, versioned JSON-lines client and revision-checked record
transactions. A canonical-path lock rejects a second cooperating owner.

Saved definitions and recoverable drafts are separate. Explicit Save commits a
captured definition and retires only the corresponding recovery record in one
optimistic transaction. A delayed acknowledgment cannot clear newer edits.
Catalog membership, request location, environment selection, history, and the
desktop session also use native records.

Existing legacy GUI documents are converted once through a fenced source
capture. Migration seals an exact backup, prepares and validates an isolated
target, records a durable activation receipt, and can recover a prepared
activation after restart. Source values are never overwritten in place.

## Network Execution

- HTTP supports methods, query rows, headers, authorization, text/form/file/
  multipart bodies, redirects, timeouts, response limits, explicit proxies,
  in-session cookies, binary responses, cancellation, history, and export.
- WebSocket supports handshake query/headers/auth/subprotocols, bounded text,
  binary, ping, pong, and close messages, cancellation, logs, history, and
  isolated pre/post request scripts.
- GraphQL supports HTTP queries, introspection, and
  `graphql-transport-ws` subscriptions.
- SSE supports filtered event streams and bounded reconnect behavior.
- Socket.IO supports namespace/path/auth configuration, dynamic events, and
  payload logs.
- MQTT supports TCP/TLS/WebSocket endpoints, authentication, last will,
  subscribe/unsubscribe, publish, QoS, retained messages, and topic logs.

All network adapters use Rustls with an explicitly installed pure-Rust provider.
Ambient operating-system proxy variables are ignored. Only
`RUSTMAN_HTTP_PROXY` and `RUSTMAN_HTTPS_PROXY` configure a workspace proxy, and
only requests with the workspace-proxy setting enabled use it.

Certificate and hostname verification cannot be disabled for the native
WebSocket transport; an unsafe request is rejected instead of silently using a
foreign TLS path. HTTP cookies are shared across requests for the running
desktop session but are not yet persisted across application restarts.

## Request Scripts

Request scripts run in a separate process through `rustman-script-api`. Boa owns
JavaScript evaluation; the worker exposes no host filesystem, process, module,
or network capability. Input/output bytes, loop iterations, recursion, stack,
wall-clock time, console output, and cancellation are bounded.

Both desktop and CLI use the dedicated `rustman-script-worker` executable, not a
hidden mode of the host binary. A package resolves only its Resources helper;
normal executable installations resolve a sibling helper. Same-checkout Cargo
builds can resolve the matching core target profile. An explicit absolute
`RUSTMAN_SCRIPT_WORKER` override never silently falls back when invalid. Build
helpers with `scripts/rustman/run-dev.sh` for development. Missing helpers produce
an actionable error only when a script is required, not when opening the GUI.

HTTP and WebSocket pre-request scripts can update the execution copy and the
selected environment through revision-checked writes. Post-request scripts see
the HTTP response or WebSocket handshake response. WebSocket text payloads can
be edited; binary and control payloads remain typed bytes and cannot be replaced
through the text-oriented script API.

The worker provides Hoppscotch-style `pw.test` and `pw.expect` assertions with
bounded structured results. `pw.response` exposes parsed status, body, headers,
cookies, and duration values, while `pw.env` provides explicit `get`, `set`, and
`unset` operations. The original `request`, `response`, and `env` globals remain
available for direct mutation of the owned execution copy.

## Guarantees

- One active execution per native request identity.
- Bounded command, event, response, record, script, and migration payloads.
- First terminal transition wins; stale events cannot finish a newer execution.
- No implicit retry after an uncertain storage or remote acknowledgment.
- Incompatible schema, protocol, or record versions fail closed without reset.
- Saved editor templates never receive resolved environment values.
- Core crates forbid unsafe code and do not depend on GUI modules.

## Verification

From the repository root:

```sh
cargo test --manifest-path rustman-core/Cargo.toml --workspace --all-features --locked
cargo clippy --manifest-path rustman-core/Cargo.toml --workspace --all-features --all-targets --locked -- -D warnings
cargo fmt --manifest-path rustman-core/Cargo.toml --all --check
bash rustman-core/scripts/check-boundaries.sh
bash rustman-core/scripts/check-desktop-boundaries.sh
bash rustman-core/scripts/check-pure-rust-network.sh
```

Run `scripts/rustman/verify-release.sh` for the complete cross-workspace,
real-process, release, purity, and dependency gate.
