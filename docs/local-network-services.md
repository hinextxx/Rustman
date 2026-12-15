# Local Network Services

Rustman local services are real loopback listeners, not GUI mock data. They use the same protocol
paths that a remote client uses and are available through a reusable service library and the
`rustman-sim` executable.

## Safety Model

- The default bind address is `127.0.0.1:0`, which selects an available local port.
- A non-loopback bind is rejected unless the caller explicitly enables network exposure.
- Delay, event count, profile name, and scenario input are bounded.
- Stopping a simulator cancels its listener and waits for the server task to finish.
- MQTT runs in a kill-on-drop worker process so all broker threads and the listener are reclaimed.
- Runtime state is ephemeral. Persisted profiles will contain configuration, not a false running
  state.

## Available Services

| Protocol | Endpoints and behavior |
| --- | --- |
| HTTP | Health, request echo, arbitrary status, bounded delay, redirect, Basic/Bearer auth, cookies, and binary response |
| WebSocket | Text/binary echo, ping/pong, deterministic server push, close, and explicit Text/Binary events on `/ws/live` |
| GraphQL | Introspection, variables, deterministic errors, a mutable counter, and bounded WebSocket subscriptions |
| gRPC | Built-in unary/streaming fixture, or one imported custom unary method with a fixed response, status, metadata and delay |
| SSE | Named multiline events, IDs, retry hints, `Last-Event-ID`, bounded event count, and interval |
| Socket.IO | Root and configured namespaces, JSON/binary echo and acknowledgement fixtures, polling/WebSocket transport, and explicit JSON-plus-attachment events |
| MQTT | MQTT v3.1.1 broker with wildcard subscriptions, retained messages, QoS 0/1/2, and bounded payloads |
| TCP | Byte-stream echo or a fixed Hex response per received fragment, bounded delay, connection limit, and live peer list |
| UDP | Datagram echo or a fixed Hex response, bounded delay, and source/destination telemetry |

MQTT is hosted in a supervised `rustman-sim` worker because the established pure-Rust `rumqttd`
broker owns blocking server threads. Process supervision preserves reliable stop behavior without
reimplementing MQTT.

## Command Line

```sh
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-sim -- http
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-sim -- websocket
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-sim -- graphql
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-sim -- tcp
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-sim -- udp
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-sim -- sse
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-sim -- socket-io
cargo run --manifest-path rustman-core/Cargo.toml -p rustman-sim -- mqtt
```

Use `--json` for machine-readable endpoint discovery and `--duration-ms` for bounded smoke runs.
Use `--allow-network` only when intentionally binding a non-loopback address.

## Desktop

Open **Network Services** from the primary module rail to start or stop a service.
A running service displays its actual bound endpoint. **Copy endpoint** copies
that address for an independently configured external client; it does not navigate,
change another editor, create a request or start a connection. Client and service
configuration, data and runtime intent remain independent.

HTTP route authoring offers a **New route** dropdown with Fixed JSON, Delayed JSON,
Error response and Failure then success presets. Each appends an unused
`/api/preset-N` path; none starts a listener or overwrites a route. Edit the ordinary
route fields/sequence before starting. An invalid current draft must be corrected
before adding another route. The finite sequence returns 503 then 200, after which
it stops matching; later candidates may match, otherwise the result is 404.

The running panel distinguishes **Configured binding** from **Listening**. A
configured port of zero is an ephemeral-port request, not the actual endpoint.
Traffic identifies configured route index, run epoch, hit and response position.
Prepared responses do not prove peer receipt. **Clear** removes retained diagnostics;
**Reset** resets supported scenario state, including HTTP sequence cursors. **Stop**
releases the listener and cancels pending delays. These actions do not modify a
Rustman client.

The desktop package bundles `rustman-sim` as the supervised MQTT worker. During source-tree
development, `scripts/rustman/run-dev.sh` builds and configures the worker automatically. Set
`RUSTMAN_SIM_WORKER` manually only when launching the desktop executable directly.

### Manual Events and Runtime Inspection

A running WebSocket, SSE or Socket.IO service can send a manually composed event
to its current receivers. **Send once** does not save the message or retry it.
WebSocket Text/Binary uses `/ws/live`; SSE uses `/sse/live` with an event name and
ID. These endpoints are separate from existing echo/periodic fixtures. Manual
SSE has no replay, including for `Last-Event-ID`. Socket.IO emits a JSON value
under a non-reserved event name in the configured namespace. With attachments,
argument 1 is JSON and argument 2 is an ordered binary array, not arbitrary nested
binary placeholders. An empty attachment remains an attachment, not a text value.

Messages are limited to 16 KiB. WS/SSE queues retain at most 32 events; lag ends
the affected stream rather than accumulating unbounded history. No-peer and
partial queue failures are explicit. Queue acceptance is not peer delivery.
WebSocket authoring separates Text/Binary frames from Text/JSON/Hex input. Format
conversion preserves bytes or reports an error; Binary uses Hex. **Load file**
accepts regular files <=16 KiB; Text/JSON loading requires valid UTF-8. Socket.IO
accepts at most eight named files totaling <=256 KiB. A canceled, invalid, or stale
file selection preserves the existing draft. Loading or removing files never
sends or saves an event. Rooms and per-peer acknowledgements are not part of this
action. Socket.IO uses the bounded upstream queue. Stop retires the composer
instance. Reopening starts an empty session-only draft, including after restart.

**Runtime** shows an explicitly refreshed current-instance snapshot: configured
binding, actual endpoint, uptime, available listener-task state, observation and
reset counts, and narrowly scoped manual receivers. Manual receivers are not a
total connection count. Observations are not request, throughput or delivery
metrics. Reset preserves lifetime observations; a new instance starts new counts.
Unavailable worker liveness is labeled rather than inferred.

### Custom gRPC Responses

While the gRPC service is stopped, open **Custom response**:

1. Choose **Import .proto** or **Import descriptor set**, then search for a unary
   or server-streaming method. **Output fields** shows its loaded type. The guide
   reserves 128 fields for each direction (256 total), stops at depth eight and
   labels truncation; it never changes the schema or restricts valid message fields.
2. Edit one output JSON object for unary, or a JSON array for a finite stream.
   Streams also expose an interval and terminal status. Use protobuf JSON:
   64-bit integer strings, base64 bytes, and at most one member of each oneof.
3. Optionally set unique lowercase `x-*` ASCII response metadata. Existing service
   delay, status, authentication and TLS configuration remains separate.
4. **Validate only** checks every response without applying or executing it.
   Choose **Validate and apply** to store the configuration in the workspace.
   This does not open a listener. Closing without applying preserves the previous
   configuration; no separate network-service Save action is required.
5. Start explicitly. Only the selected custom method is implemented; reflection
   describes imported signatures, but other methods return Unimplemented.
6. **Use built-in fixture** requires a second confirmation and restores the existing
   fixture configuration. Custom client/bidirectional streams are unsupported.

Descriptors are bounded to 256 KiB, 64 files and 512 methods; each custom message
to 64 KiB. Finite streams allow 1-32 messages, 256 KiB total, 10-10000 ms intervals
and at most 300 seconds. Tonic and prost-reflect perform protocol framing and
value conversion. A configured pre-response error has no body; a stream's terminal
status follows its messages. Calls have bounded concurrency and lifetime; Stop
cancels outstanding work. Reloading a profile never starts it.

## Architecture

- `rustman-simulator-api` owns stable commands, results, lifecycle events, and the control port.
- `rustman-application::simulators` validates intent and exposes use cases to hosts.
- `rustman-simulator` owns listeners, protocol server adapters, telemetry, and shutdown.
- `rumqttd` runs behind a private supervised worker boundary owned by `rustman-simulator`.
- `rustman-infrastructure::simulator` composes the concrete service behind the application port.
- `rustman-sim` is a standalone host over the same implementation used by desktop integration.

Every service must pass a loopback test through Rustman's production client adapter before it is
exposed in the GUI.

## Raw Socket Workflow

1. Configure a TCP or UDP peer independently. In **Realtime**, enter its address.
   Rustman **Network Services** can also expose a listener to external clients.
2. TCP uses **Connect**. UDP uses **Start listening** to bind a local IP/port;
   this does not perform a peer handshake or check remote availability.
3. Choose Text (UTF-8) or Hex, enter a payload, and choose **Send**. Hex accepts
   whitespace-separated complete byte pairs. Empty UDP datagrams are supported.
4. Inspect TX/RX counters and byte-preserving traffic. The shared selector also
   changes the log presentation; invalid UTF-8 is lossy only in Text display.
   The separate original-byte download action saves a `.bin` file without conversion.
5. Save the request into Collections, create another request with **+**, and switch
   between their independent inputs. The request menu provides Rename, Duplicate,
   Close and Delete. Dirty Close requires explicit discard confirmation.
6. Quit normally and reopen. Native request drafts, saved revisions, active socket
   request selections and simulator configuration recover through Turso; clients and
   services remain stopped. Saved requests can be reopened from Collections.

Each protocol can have multiple native requests. Switching requests within TCP or UDP
closes that protocol's current socket and clears its transient traffic. The other
protocol is unaffected. Late events from a retired editor cannot update the new one.


Endpoint, payload, bind and timeout fields support `{{name}}` and `<<name>>` templates.
Use the Environments panel to select an environment. **Variables** opens a bounded
native JSON editor for request rows, for example:

```json
[{"key":"message","value":"00 ff 41","enabled":true}]
```

Enabled request variables override environment values. Templates remain unchanged in
storage; only fields needed by the current action are resolved. UDP listening does
not require destination/payload variables. Changing environments does not retarget
an established TCP connection: reconnect to change its destination. Storage errors
remain explicit; saving configuration never persists sockets or traffic.

TCP receive entries are arbitrary stream fragments, not packet or application-message
boundaries. Fixed TCP responses are generated once per received fragment. TCP sends
are limited to 1 MiB; canceling a partial write closes the stream to avoid unsafe retries.
UDP sends are limited to 65507 bytes, but the OS/path may impose a smaller limit; an OS
send rejection is surfaced as an error. A successful UDP send is not a delivery acknowledgment.

Client logs retain at most 256 rows and 2 MiB of payload/summary bytes per protocol.
Readers, runtime queues, TCP peer counts, and server replies are bounded. Service Stop
closes all accepted TCP peers. UDP delay handling is intentionally sequential, and
UDP datagrams can be dropped under load rather than accumulated in an unbounded queue.

TLS, broadcast/multicast controls, application framing, and packet capture are out of scope.
