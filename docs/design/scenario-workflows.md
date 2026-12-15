# Scenario workflow contracts

Scenarios extend the finite Runner through explicit authored steps. Each step
owns a StepId, label, saved RequestId, action, bindings and business rules. The
saved request may appear more than once; its identity is never replaced by a
synthetic execution identity. Scenario reports retain the ordered step/request
mapping next to the ordinary finite-engine results.

Scenario profiles are workspace records in native-scenario-profiles. Existing
quick collection profiles remain a separate first-class convenience; this is
not a compatibility converter or another protocol engine. Both use the same
RunPlan, RunnerExecutor, cancellation and finite iteration loop. Unknown scenario
versions, duplicate step IDs and corrupt records fail without overwriting data.
Record updates use the existing Turso worker and optimistic revision boundary.

Capture reads authoritative saved definitions and environment from one workspace
projection. A later saved request edit cannot mutate that captured run. Bindings
override request variables only for their step; explicit variable bindings read
the run environment. Every variable binding participates in preflight even when
no request field references its destination. Runtime input prompts, static review,
portable inspection and CSV row admission share this dependency check. Bindings
resolve before the current step's scripts; only earlier script/extractor output
can supply them. Literal binding values cannot contain template delimiters.
Actions are validated against the saved protocol before transport; the existing
finite adapter actions are lowered internally, not stored as business assertions.

Limits are 100 authored steps, 100 iterations, 1000 executed rows, 512 KiB profile,
8 MiB captured definitions, 128 bindings/64 KiB per step and 16 KiB per binding.
The scenario profile archive retains at most 64 profiles/2 MiB. Reports remain
metadata-only and bounded to 2 MiB; no binding or expected value is exported in
the report. User-authored names are not secret-scanned.

Initial qualification is a standalone executable, not a unit suite. It owns a
real Turso workspace and loopback HTTP server, verifies repeated request steps,
saved snapshots, independent rules, stale-save rejection and repository reload.
GUI authoring uses the embedded Runner Scenario workspace. Native portable exchange
and headless execution are implemented; see Portable and headless execution below.
Application qualification alone is not native acceptance.

## Typed business rules

The shared rule evaluator accepts exact integer comparisons, inclusive ranges,
absolute/relative tolerances, text predicates, original message-byte comparisons
and explicitly typed expected variables. Integers retain signed/unsigned 64-bit
precision; mixed integer/float comparisons reject unsafe conversion rather than
rounding into a pass. Tolerance is max(absolute, relative * abs(expected)).
Original byte assertions currently require MQTT or WebSocket; HTTP/GraphQL/gRPC
expose rendered text and must not claim original wire-byte inspection.

Expected variables read the run environment before protocol traffic. JSON string,
number and boolean types are explicit. Missing or invalid values fail without
sending. Reports contain fixed rule outcomes, never expected/actual values.
The native scenario editor offers ordered step selection, duplicate/reorder,
saved request/action selectors, environment and execution limits. Basic rules use
the existing visual Kit editor. Bindings use Kit table/input/select controls;
framing and extra gRPC input messages have dedicated typed editors. Advanced JSON
retains uncommon fields through the same validated DTOs. Save is
explicit; Run saved is disabled for dirty drafts. Runtime inputs remain run-local.

At most ten scenario summaries within 2 MiB are retained separately from quick-run
history. They preserve the step/request mapping and survive restart; invalid saved
records are not overwritten. Export includes the mapping but no inputs or event bodies.

Scenario iterations reset to the captured environment plus their dataset row.
Extracted/script-produced values do not carry into the next iteration. Each
iteration owns a new RUN_CORRELATION_ID, stable across its steps. Saved inputs,
bindings, extractors and datasets cannot redefine it. A script that removes or
changes it causes the following step to fail rather than corrupt correlation.

Each execution position also receives a read-only STEP_CORRELATION_ID composed
from the iteration identity and stable step ID. It is different for repeated
references to one saved request. Extracted values, saved variables, runtime
datasets and authored bindings cannot overwrite either reserved correlation.

## MQTT command and business reply

The explicit MQTT Command / Reply action reuses the finite MQTT adapter session,
not an interactive connection or new MQTT stack. It acknowledges subscription to
a distinct exact reply topic before publishing a non-retained command. The
command and reply JSON pointers must contain the generated STEP_CORRELATION_ID.
Matching transport acknowledgements alone do not pass the action. A non-retained
reply on that topic with the correct correlation is evaluated by business rules.
Wrong topics/correlations and retained messages consume the bounded receive budget
but cannot pass. The first matching business reply is final, including failure.

The initial topic support is exact topics (no wildcards), optionally containing
RUN_CORRELATION_ID or STEP_CORRELATION_ID. No arbitrary topic bindings, retries,
Last Will, hidden writes or publish replay are enabled. Cleanup is acknowledged
through the existing isolated runtime port, including deadline and Stop paths.
Kit inputs expose topic and both JSON pointers next to the action selector.

## Listener ownership

The application scope registry retains listener owners independently of pending
ready/event futures. Readiness comes from a protocol acknowledgement, never a
sleep or local enqueue. Each run may own four scopes, each limited to 256 events,
1 MiB cumulative data and a maximum five-minute lifetime. Overflow is terminal;
already queued partial data cannot turn that failure into success.

Close cancels the owner and waits up to five seconds for its cleanup outcome.
Dropped ready/event/close waits retain the owner for explicit cleanup. A stalled
driver is aborted and labeled unacknowledged, not reported as safely released.
Scope bodies have no Debug/serialization path into reports. The policy exposes an
port for protocol-specific Listen/Await adapters. The qualification WebSocket driver is a fixture, not another
product protocol implementation.

## HTTP-triggered SSE completion

SSE Listen starts a named bounded scope and waits for the actual HTTP event-stream
handshake. Later HTTP steps can trigger work and extract its job ID; Await event
matches a JSON string pointer to a run-local variable before evaluating business
rules. Early events stay buffered while the HTTP response arrives. Close listener
is explicit; mandatory iteration cleanup also runs after errors, timeout and Stop.
Scope references must use the same saved SSE request, follow Listen, and not follow
Close. Reusing a scope name in one iteration is rejected before network activity.

The unmodified reqwest-eventsource Never retry policy is selected through an owned
adapter constructor, leaving interactive SSE reconnect behavior unchanged.
Unexpected stream termination fails closed even if unmatched data was queued.
This initial workflow expects a continuous event stream until explicit cleanup;
it does not interpret EOF as a business-success signal. Limits cover delivered
events and aggregate data; they are not a claim about upstream parser buffering.

Scenario reports retain separate per-iteration listener cleanup outcomes. A cleanup
failure stops the run without replacing the original request's failure details.
The quick collection runner still rejects SSE instead of guessing an action.

## Socket.IO finite exchanges

Socket.IO ACK and Socket.IO Event are separate explicit scenario actions. Each
uses a new adapter runtime and namespace, waits for namespace connection before
one emit, and never retries or replays it. ACK messages must carry the active
execution envelope; an ordinary server event named like an ACK cannot satisfy
the action. ACK payloads and event arguments retain the upstream argument-array
shape, so a single object is addressed as /0/property rather than /property.

Correlated events match a literal event name and JSON pointer to the generated
STEP_CORRELATION_ID already included in the command. Business rules then evaluate
that reply. Connection, transport delivery or an ACK alone does not imply that
the business operation succeeded. The configured ACK deadline remains an adapter
operation failure when the port exposes no typed timeout; the overall step
deadline is distinctly TimedOut. No string matching of transport diagnostics is
used to invent a timeout classification. Binary attachments remain disabled for
these scenario actions. Existing interactive attachment support is unchanged.

## Finite GraphQL and gRPC streams

Explicit GraphQL subscription and gRPC server-stream actions inspect a prefix of
1-100 messages. Every message must satisfy the authored business rules; the first
failure stops the step. Extractors expose the final inspected message only. Rule
counts accumulate across messages, while the report retains one fixed outcome
per authored rule (the final inspected message, including the first failure).
Received payloads and credentials are not persisted in reports. Delivered data is
limited to 1 MiB per step, in addition to existing adapter message/queue limits.

A passed prefix is not a claim about eventual stream completion. The runner closes
its stream locally after the requested count; final transport-status assertions
are rejected. EOF before that count, GraphQL operation errors, gRPC errors, excess
data, deadline and Stop do not pass. Ordinary collection runs remain query/mutation
and unary only. Capture validates the selected GraphQL operation or gRPC descriptor
before execution. Server streams with client-streaming input are not admitted here.

GraphQL uses the existing graphql-ws-client adapter without automatic HTTP
introspection, and gRPC uses the existing tonic-backed GrpcService. No retries,
replay, protocol implementation or alternate target is introduced. Ownership stays
with the executor even if the execution future is dropped; cleanup waits up to five
seconds for runtime shutdown or the gRPC task's terminal outcome. This is local
resource-release evidence, not a remote application acknowledgement.

## Industrial input and execution boundary

A step source is now explicit: a saved network request or a scenario-owned Modbus
TCP read definition. Industrial steps do not need a placeholder HTTP request and
do not copy configuration from a service or borrow an interactive client session.
The native editor exposes Add Modbus input with a typed Kit form and validated
Advanced JSON, alongside ordinary bindings and business checks. Scenario definitions
are saved atomically in the existing repository. Earlier development formats are
not migrated or silently rewritten.

The shared execution loop uses the step UUID as an internal input key for inline
sources. The scenario report explicitly sets saved request identity to null for
these rows; it never claims that this key names a persisted network request.
Network steps retain their real saved request identities. Both kinds keep stable,
independent StepIds across repeated execution.

Application policy calls IndustrialReadPort. Only runner-host composes the existing
IoT API, IPC client and point decoder. Domain/application gain no dependency on IoT
protocol stacks, process management or GPUI. The bridge creates a dedicated worker
for each step, performs exactly one typed read, disconnects and awaits worker exit.
Cancellation or timeout never resumes a partially consumed IPC request or retries
an uncertain exchange. Cleanup has a five-second bound and failure stops the run.

Modbus output is JSON with decoded `value` and raw register/bit `raw` arrays. Use
`/value/0` for the first typed point. Existing Point decoding owns integer widths,
byte/word order, address conventions and scaling. Unit zero is rejected by this
read-only scenario contract. Unsupported addresses/types fail before connection.
Explicit TCP write/readback is available under the separate approval contract
below. RTU supports explicit read-only scenarios through the shared serial DTO and
worker; writes and automatic RTU acquisition/recovery remain unavailable. Virtual
PTY mode is explicit, with no automatic fallback from physical serial.

## OPC UA read and notification boundaries

OPC UA scenario sources contain 1-64 NodeIds, endpoint path and bounded timeouts.
Sources explicitly select anonymous None or qualified Basic256Sha256/SignAndEncrypt.
Secure runs require explicit trusted PKI, client certificate and matching private
key paths. Missing/mismatched identity fails adapter admission before discovery.
There is no automatic trust or security fallback; files must remain stable during
connection. Sign-only and username/password scenario identities remain deferred.
Portable export replaces local PKI paths with explicit run bindings. Existing
interactive security capabilities are independent.

Batch reads inspect every returned node's quality and completeness before any
business assertion. Output is `values`, including typed value, good/status, source
and server timestamps. Bad quality or a truncated preview fails the step. The
owned IoT adapter now exposes a typed `truncated` flag; no protocol stack changes
were made. The anonymous simulator's PKI lookup is under the configured temporary
directory rather than the source checkout. Upstream missing-certificate warnings
are expected for this explicit unencrypted fixture, not evidence of secure support.

Notification checks create an isolated subscription, wait for actual callbacks,
and sample 1-100 fresh latest-value snapshots. Every node must have received its
first value, unchanged local receive timestamps do not increment the count, and
all observed snapshots undergo business rules. Results retain authored node order.
The existing adapter stores latest values, so this action does not promise every
Publish event, lossless history or detection of all intermediate changes. Polling
is bounded to 3000 snapshots at 100 ms plus the configured deadline and 1 MiB total
delivered data. Successful completion awaits unsubscribe and disconnect, then local
worker shutdown. Failure, timeout or Stop closes the owned worker without replay.

## CoAP resource exchanges

Explicit `CoapExchange` selects an expected native reply code, such as `2.05`,
`2.04`, `2.02` or an intentionally checked `4.04`. Codes are not mapped to HTTP
status fields. Body rules use original delivered bytes. The existing CoAP service
owns token matching, block transfers, peer isolation and socket shutdown. Runner
opens an independent service per step and never replays a mutation; any CON
reliability remains upstream-owned. Failure/Stop does not imply remote rollback.
CoAP Observe and DTLS are not part of this finite resource milestone.

## Raw replies

TCP uses an explicit fixed 1-65536 byte prefix or a 1-16 byte delimiter with a
maximum 65536-byte frame. Body checks exclude the delimiter. This inspects one
frame, not the whole stream; trailing bytes are discarded when the isolated step
closes. No message boundary is inferred from a socket read. UDP resolves a single
destination and accepts one datagram only from that exact endpoint. Unrelated
peers are ignored within a 256-event/1 MiB delivery budget. Transport completion
is not application success; business assertions remain the author's responsibility.
There are no automatic sends/retries, session reuse or rollback after interruption.

## Serial and finite input streams

Serial reuses the raw frame policy and existing pure-Rust serial adapter, including
explicit virtual-PTY admission. No line endings are appended, no physical framing
is silently changed and unsolicited bytes need authored business/correlation checks.

A gRPC input-stream action sends the saved initial message and up to 99 additional
literal JSON messages, validating all messages before opening the call. Additional
messages currently disallow templates; the saved initial message supports normal
run variables. Admission awaits bounded queue capacity concurrently with receiving.
Inputs are half-closed after one send each. Client-only streams require one checked
reply and final OK status. Bidirectional streams inspect a 1-100 message prefix
after all inputs were admitted; this is not a whole-stream completion claim.

## Explicit Modbus writes

Write/readback actions require a separate, ephemeral approval of the exact captured
profile. Capturing a new run never inherits permission. The native input dialog
shows endpoints, units, targets and raw values with an unchecked approval control;
Cancel sends nothing. A changed profile invalidates the review. Writers require
one iteration, Stop on failure, no dataset and literal targets/values. Raw bool
coils or uint16 registers use the existing IoT write preview; read-only Modbus
address areas and invalid counts/types fail before traffic. One acknowledged write
is followed by one exact raw-value readback, then optional decoded business checks.
Failure/Stop may leave a remote effect; there is no retry or compensating rollback.
Readback equality is not evidence of physical actuation. Other industrial write
protocols are not enabled by this capability.

### Simulator access policy

Modbus TCP/RTU services reject remote writes intersecting enabled `ReadOnly`
holding/coil points before mutating memory, including every register of a typed
point and every address of a multiple-write request. Local value generation is
independent of remote permissions. Unconfigured addresses retain the memory
model's default write behavior. `scenario_writes` retains the `readonly-metadata`
reproducer, now requiring rejection and no readback after failure. Read-only
input/discrete address areas are separately rejected before I/O. See
[the access contract](modbus-service-access.md) for limits and evidence.

## Additional PLC reads

Inline `PlcRead` inputs select S7, FINS, Mitsubishi MC or EtherNet/IP and one
scalar target through the existing isolated IoT worker. Public adapter APIs own
address parsing and wire operations. The options allowlist is protocol-specific;
no writes, polling, array/tag browsing or automatic reconnect are implied.
Other industrial protocols remain outside this qualified scenario action set.
Support is experimental internal loopback evidence, not external-device coverage.

## Portable and headless execution

### Native authoring and results

Open a collection's Run collection view, then Scenarios. Collection execution
and authored scenarios have separate controls and recent-result lists. A scenario
may reference one saved request multiple times with independent step identities.
Common Modbus, OPC UA and PLC inputs use typed native forms; Advanced JSON retains
additional routing fields. Both modes validate the same DTO before switching or
saving. Invalid JSON remains editable. Closed editor drafts remain in memory
while that Runner view is retained; Save is required for persistence. Application
exit or replacing the collection view is not a draft persistence mechanism.

Import selects a portable file and previews fresh copies of its saved inputs and
scenario. Confirmation applies one revision-fenced atomic transaction; preview
does not execute traffic. Excluded authentication blocks import rather than
silently creating an anonymous workflow. Export requires a saved, unchanged
scenario and does not include any write approval. Native picker cancellation is
non-mutating. Review all authored text before sharing.

Recent scenarios retains at most 10 summaries within 2 MiB in the current
workspace. Opening a result does not execute it. Filtered rows retain their step
IDs; Details expands the selected safe outcome. Inputs and event bodies are not
stored in these summaries, but user-defined names are not automatically redacted.
Stop waits for matching terminal cleanup; it cannot undo a remote write.

### CLI boundary

The runner exposes `scenarios`, `export-scenario`, `run-scenario`,
`inspect-scenario` and `run-scenario-file`. Saved commands require explicit database,
workspace and storage-worker arguments. Portable commands reject those arguments
and capture the bounded file directly in memory; they never open user storage.
Both use the same immutable capture, actions, runtime-input binding and cleanup.

The version-1 `rustman-scenario` envelope is limited to 2 MiB and contains one
profile plus deduplicated saved inputs. UUIDs are internal packet references, not
authorization to look up records in another workspace. Import/execution does not
include a write grant. Known credentials and variable/environment values follow
existing exclusion policy. Removed authentication is explicit and blocks execution
rather than silently downgrading to anonymous. Local TLS/proxy/file dependencies
remain unsupported portable requirements; API keys and variables use bounded stdin.
URLs, scripts, bodies and literal bindings can still contain secrets: review before
sharing. Portable runs deny artifact reads, including files introduced by scripts.

`--approve-writes` is explicit approval of the exact file/saved profile captured in
that CLI invocation. Review targets and raw values first. It neither persists nor
bypasses single-iteration/no-dataset/write-readback policy. Without it, no step runs.
JSON reports retain authored identities and cleanup. JUnit uses step identities
to disambiguate repeated saved references; it does not export values. Output failure
has exit code 4 even when protocol execution succeeds. Other codes are 0 completed,
1 failed, 2 invalid input and 3 canceled. SIGINT closes current owned transports.
Cleanup rows transfer to one report rather than accumulating across executor reuse.

Example (Bash, after sourcing scripts/rustman/paths.sh):

```bash
runner="$CARGO_TARGET_DIR/debug/rustman-runner"
"$runner" --database /absolute/workspace.db --workspace WORKSPACE_UUID \
  --storage-worker "$CARGO_TARGET_DIR/debug/rustman-storaged" scenarios
"$runner" inspect-scenario --input /absolute/scenario.json
"$runner" run-scenario-file --input /absolute/scenario.json \
  --report "$RUSTMAN_ACCEPTANCE_ROOT/result.json" \
  --junit "$RUSTMAN_ACCEPTANCE_ROOT/result.xml"
```
