# SNMP Client and Independent Read-Only Agent

This owned adapter integrates unchanged `async-snmp =0.18.1` through its public
UDP client and typed value APIs. It is not a BER/USM implementation. Definitions
and observations live in `rustman-iot-api::snmp`; the GUI/application do not import
the stack. The industrial daemon registers a typed read-only connector. The
industrial client page uses GPUI Kit controls and a separately owned worker.

## Admitted Scope

- SNMP v2c over UDP only. Endpoint preparation may resolve a host and opens the
  owned UDP socket, but does not prove agent reachability. No automatic discovery
scan, authentication downgrade, SET, v3, notifications or TCP client path is exposed.
- Explicit GET/GETNEXT for 1..16 numeric OIDs, GETBULK with 1..16 repetitions,
  and a strict subtree Walk with at most 512 rows and 64 response pages.
- One 100..30000 ms overall deadline covers an operation; upstream timeout
  retries are disabled. Its bounded read-only `tooBig` splitting may split a GET
  batch. That is not write/publish replay, and no writes are admitted here.
- Exact signed/unsigned values, byte strings, exception kinds, OID/IP values and
  unknown wire tags are retained. TimeTicks remain ticks, not invented wall time.
- A 256 KiB serialized observation budget and upstream bounded UDP receive
  allocation prevent unbounded result retention. Oversized/out-of-order pages
  fail visibly. A row/page/byte/deadline stop is incomplete, not a successful
  entire-subtree traversal. A backward out-of-subtree OID is rejected too.
- Local observation time is captured once per completed upstream read/page;
  it is not a source timestamp or proof of an atomic snapshot.
- Upstream detailed errors can include bindings. Only safe error categories and
  protocol status/index are returned. Connection Debug redacts the community.
  V2c still transmits community and payload in plaintext; use trusted networks.
- Explicit disconnect retires all owned endpoint handles. Dropping a canceled
  command does not retry; UDP request correlation remains owned by upstream.

No crypto feature is selected in this basic product adapter. The separately
retained upstream qualification executable investigates the RustCrypto path;
enabling it for v3 requires additional security/lifecycle evidence. The existing
industrial workspace runtime satisfies the upstream minimum. No desktop runtime
pin update or protocol dependency in GUI-facing crates is needed.

## Finite Acceptance

```bash
source scripts/rustman/paths.sh
cargo run --offline --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-snmp --example read_workflows
cargo clippy --offline --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-snmp --lib -- -D warnings
cargo build --offline --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --bin rustman-iotd
RUSTMAN_IOTD_PATH="$CARGO_TARGET_DIR/debug/rustman-iotd" cargo run --offline --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --example snmp_boundary
```

The example uses an independent upstream agent plus upstream-encoded semantic
error peers. It observes exact values/missing OIDs, complete and limited walks,
retained partial rows on deadline, binary byte limits, wrong communities, invalid
input without traffic, duplicate/backward OIDs and fixed-cardinality shape
rejection. It also checks cancellation/no timeout replay and rebinds released
client/agent ports. The service fixture has an explicit 8192-byte response budget
instead of assuming the host accepts maximum-sized UDP datagrams.

Evidence is written only under the volume-scoped acceptance root; the executable
has a 20-second overall deadline. These are internal wire/adapter workflows, not
unit cases, native UI acceptance, external hardware qualification or a complete
hostile-peer/conformance suite.

The daemon workflow additionally covers strict typed envelopes, conflicting or
unknown security rejection, credential-safe command Debug, no-traffic invalid
commands, stale-session rejection and disposal after a canceled IPC response.
A canceled JSON-line request must not reuse its transport: the owned child is
retired and its UDP address is released. The child can report a broken pipe when
its late response meets the closed owner; this is not successful completion of
the canceled read. Agent admission uses separate typed commands, never a client
configuration shortcut.

## Desktop Workflow

Open Industrial protocols / SNMP, enter host/port and an explicit community,
then Connect. This prepares a UDP endpoint; only Read proves reachability.
Choose GET/GETNEXT/GETBULK with space/comma-separated numeric OIDs, or Walk with
one subtree root and explicit row/page limits. Poll is manual, single-flight,
and waits the chosen interval after completion. Incomplete/error results stop
polling; switching protocol/module pauses it. Stop polling lets a pending read
finish, while Cancel/Disconnect retires the owned process and its transport.

The virtualized read-only table retains the latest bounded observation, exact
wire type and local receive time. Cell text previews stop at 256 characters;
row and whole-observation JSON copy preserve exact uint64/binary values.
Clear changes observations only. No write/delete action is offered for peer OIDs.

Save stores inactive host, deadline, read and polling-interval definitions in the
existing GUI Turso session. Community strings are runtime-only and must be
re-entered after restart; no credential is added to backups or export. Polling,
connections and observed values are never restored. Default unused definitions
are omitted canonically so strict whole-session equality remains valid.

The finite `cargo run --example snmp_workspace_workflow` exercises the production
GUI worker and application definitions with an independent upstream agent and
real Turso restart. Build `rustman-iotd --example snmp_boundary` first and set
`RUSTMAN_IOTD_PATH` to the shared helper. Its `--agent-fixture` mode accepts only
loopback peers and ends on stdin closure or a ten-minute deadline. Native
Save/reopen is verified separately; no external-device or v3 claim is inferred.

## Independent Agent Boundary

The owned `service::SnmpAgentService` uses the unchanged upstream `agent` feature.
No crypto provider or wire codec is added. A credential-free `SnmpAgentDefinition`
contains a literal bind address, one numeric subtree and up to 512 named OID seeds
within 256 KiB. Integer32, Counter32/64, Gauge32, TimeTicks, binary octet strings,
IPv4 and object identifiers retain their exact kinds. Values are bounded to 1024
bytes where applicable; canonical OIDs and subtree containment are checked before
binding. No built-in MIB objects or sample points are injected.

`SnmpAgentStart` separately carries runtime-only community and explicit network
exposure acknowledgement. Debug excludes credentials and point payloads. Start
requires acknowledgement for any non-loopback bind, including wildcard addresses.
V2c is plaintext. VACM admits only the configured read subtree and v2c community;
v1, SET and v3 are not admitted. An empty table is valid but has no readable points.

Local Update changes only an existing runtime value of the same kind, atomically
checking the table budget. It does not overwrite saved seeds, transmit SET, emit
a trap/inform or automatically restart anything. Stop cancels, joins and releases
all upstream listener owners; Drop also cancels/aborts retained work as a fallback.
Agent requests use strict decoding, an 8192-byte message bound, at most eight
concurrent requests, a one-second request deadline and a 500 ms response-send
limit. Oversized wire responses are not silently presented as complete reads.

The daemon exposes StartSnmpAgent, GetSnmpAgentPoints and UpdateSnmpAgentValue plus
the existing ListSimulators/StopSimulator lifecycle. Generic simulator profiles
cannot sneak in communities. It admits at most eight agents per process and
allocates fresh identities on every start, including reuse of a prior port.
Old commands cannot mutate the replacement. Inventory exposes no credentials.
An empty generic event list does not establish whether the listener saw traffic.

```bash
source scripts/rustman/paths.sh
cargo run --offline --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-snmp --example agent_workflows
cargo build --offline --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --bin rustman-iotd
RUSTMAN_IOTD_PATH="$CARGO_TARGET_DIR/debug/rustman-iotd" cargo run --offline --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --example snmp_agent_boundary
```

Finite loopback acceptance uses an independently configured upstream client and
separately exercises the Rustman client adapter. It verifies all admitted values,
missing/protected OIDs, invalid-before-bind, malformed-input recovery, runtime
updates, unchanged seeds, stale IDs, resource limits and released sockets. Process
EOF stops all agents. This is not product GUI or external-device qualification.
