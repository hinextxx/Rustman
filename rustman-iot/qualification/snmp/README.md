# SNMP Upstream Qualification

This finite executable exercises unchanged `async-snmp =0.18.1` through public
client, agent, table and UDP lifecycle APIs. It is not a new unit suite and is
not a production protocol adapter. All sockets bind loopback with ephemeral
ports; fixture communities are not production secrets.

```bash
source scripts/rustman/paths.sh
cargo run --offline --locked --manifest-path rustman-iot/qualification/snmp/Cargo.toml
cargo clippy --offline --locked --manifest-path rustman-iot/qualification/snmp/Cargo.toml -- -D warnings
```

Use the single default-dev target. The executable has a 20-second overall deadline
and writes an exclusive PID-scoped evidence directory below the acceptance root.
It leaves no service running after the runtime exits. Registry downloads, when
needed, use Cargo without modifying the published package or its manifest.

## Qualified Basic Evidence

- V2c UDP GET, GETNEXT and GETBULK with strict decoding, exact response shape,
  strict source checks and no retries. V2c is plaintext and not authenticated
  against a network observer, even with an exact community match.
- Mixed present/missing OIDs, exact Counter64 values, binary octets, end-of-MIB,
  bounded subtree walks, and explicit failure rather than false completion at
  the result limit. Built-in extra agent handlers are explicitly disabled.
- Default read-only handler rejects SET and preserves the prior value.
- Wrong community rejection and recovery after three malformed datagrams.
- Cancellation does not retry; a fresh independent read still works.
- Explicit endpoint shutdown rejects future sends. Drop finished walk streams
  as well as clients: they retain transport handles. After all owners drop,
  the client and agent UDP addresses can be rebound.

The first capacity probe incorrectly supplied an item count where the upstream
requires bytes; upstream validation rejected it. A second probe correctly observed
built-in agent OIDs beyond the fixture subtree, so the narrowed fixture now
disables those handlers. A retained completed walk initially prevented port
release; explicit owner drop fixes the fixture without an upstream change.

## Not Yet Qualified

No physical device, routed network, exhaustive hostile-peer corpus, SNMPv1,
SNMP-over-TCP, MIB naming, v3 USM or writable SET behavior is claimed.
The selected RustCrypto features compile, but that is not v3 wire qualification.
Agent authentication/privacy also needs durable authoritative-engine handling and
explicit access policy before any product action can enable it.

The desktop's exact Tokio 1.47.1 pin cannot satisfy this upstream's minimum 1.48.
The existing standalone industrial host already resolves Tokio 1.53.1. Keep the
adapter in that process boundary; do not upgrade the GUI solely for this library.
GUI-facing DTOs must not depend on `async-snmp` or expose community strings in
error messages, tracing, row summaries or default exports.

## Independent Agent and Notifications

```bash
source scripts/rustman/paths.sh
cargo run --offline --locked --manifest-path rustman-iot/qualification/snmp/Cargo.toml --bin agent_notifications
cargo clippy --offline --locked --manifest-path rustman-iot/qualification/snmp/Cargo.toml --bin agent_notifications -- -D warnings
```

This separate 20-second fixture qualifies a v2c-only VACM read view, exact and
binary bindings, missing/write-protected OIDs, manual in-memory value changes,
v1/wrong-community denial, trap send/receive, inform acknowledgement, malformed
datagram recovery, cancellation without inform resend and explicit socket release.
Its receiver accepts only configured-community v2c input, loopback sources and
bounded binding counts. An observed source address is not authenticated identity.

The initial fixture omitted mandatory notification-prefix OIDs from the notify
view. Upstream correctly skipped sending; the corrected view includes sysUpTime
and snmpTrapOID while the read view stays restricted to configured data. Trap
and inform source ports are not interchangeable: the agent sends traps through
its read socket but informs use a separate upstream-owned transport. Record the
actual datagram source; do not label an inform as sent from the agent read port.

A control owner retains the client socket even after shutdown acknowledgement;
drop that owner as well as the client/transport before checking release. The
finite rebind check waits at most one second for runtime cleanup, not a network
operation retry. All five observed endpoints rebind after cleanup. No process
isolation or runtime exit is used to hide a retained socket in the passing case.

Trap success means local send only. Receiver InformAckOutcome::Sent means its
local acknowledgement send completed; sender success additionally observes the
corresponding reply. Neither proves application processing. Product service,
notification UI, v3 engine persistence and optional MIB naming remain separate
integration/qualification work; this binary does not add product controls.
