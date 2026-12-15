# Industrial Simulation Dynamics

## Architecture and Ownership

```text
GPUI Kit forms/table
  -> GUI controller and existing industrial client bridge
  -> typed daemon commands in rustman-iot-api
  -> rustman-iotd service registry and instance ownership
  -> rustman-iot-simulator runtime
       -> rustman-iot-application: pure validation/evaluation/transitions
       -> protocol adapter: local apply/readback and native notifications
  <- bounded snapshots and acknowledged command results

GUI Save -> existing Turso session repository -> definitions only
```

| Owner | Responsibilities |
| --- | --- |
| `rustman-iot-api` | Serializable rules, instance/revision IDs, command/result DTOs and capability descriptors |
| `rustman-iot-application` | Type-aware rule validation, deterministic evaluation, transitions and admission policy; no clocks, sockets, GPUI or adapter dependencies |
| `rustman-iot-simulator` | One bounded scheduler per running service, command queue, monotonic clock, cancellation, snapshots and target-update port |
| Existing protocol crates | Resolve point IDs to validated local targets; apply through supported APIs; report native status/notification support |
| `rustman-iotd` | Create and supervise service instances, dispatch commands, stop/join before removing ownership |
| `src/gui/industrial` | IPC admission, instance/revision fencing and UI update delivery; no generation calculations |
| GUI views/session repository | Official controls, saved drafts and explicit Save; no wire operations or runtime-state persistence |

The dependency direction is simulator -> application -> API. Application
production dependencies remain transport-free. Adapter crates may depend on the
simulator port, but the simulator crate must not import adapters. The daemon
assembles concrete implementations. Update the existing dependency contracts as
part of that owned-crate change; do not bypass boundary checks.

This is a small deterministic application service built on existing Tokio
timers/channels/cancellation, not a custom scheduler framework. No new third-party
dependency is expected for the first rule set.

## Saved Model and Rule Semantics

Add an optional typed `simulation` definition to a simulator point. Absence means
Static. Keep `SimulatorDataPoint.value` as the saved initial value; label it
Initial value in the UI. The API and persistence draft should share the typed rule
instead of hiding a JSON document in the untyped `options` map.

Proposed rule variants:

| Rule | Configuration | Meaning |
| --- | --- | --- |
| Static | None | Initialize once; no scheduled writes. Manual and supported client writes remain possible. |
| Ramp | Interval, direction, positive step, minimum, maximum, boundary action | Increase/decrease from the initial value within a typed range. |
| Toggle | Interval | Alternate a boolean from its initial value. |
| Sequence | Interval, 1-64 typed values, Once/Loop | Apply an explicit finite scalar sequence. |

Manual value changes are an operation, not a separate recurring rule.

### Numeric and Sequence Rules

- First release admits scalar booleans, signed/unsigned integers and finite
  floating-point values supported by the target adapter. Static/manual support
  for other existing types is separately capability-gated.
- Validate initial value, limits, step and every sequence entry against the
  protocol's actual type/range. Do not convert all integers through `f64`.
- Ramp direction is explicit so unsigned targets can decrement. Step must be
  positive; initial value must lie within the configured range.
- Boundary action is Hold or Wrap. Hold applies the boundary value once and
  completes. Wrap restarts at the opposite bound on the next step after crossing;
  overflow distance is discarded. No unchecked machine-integer wrap is allowed.
- Sequence Start first establishes the initial value. The first sequence entry
  is applied after one interval. Once holds its final entry and completes; Loop
  returns to its first entry. Toggle's first inversion is also after one interval.
- Float evaluation uses an ordinal-based formula rather than repeatedly adding
  to the previous float. Quantization/encoding is adapter-validated; impossible
  steps are rejected or visibly reported, never silently described as changes.
- Proposed shared interval range is 100-60000 ms. Protocol-specific minima may
  be higher; retain at least 500 ms for the current IEC104/DL/T 645 profile until
  separate qualification supports a change.
- DL/T 645 energy defaults to increasing with Hold at the valid format maximum,
  not cyclic wrap. This is a test counter, not a claim of a physical energy model.

Saved rules contain no wall-clock timestamp, task handle, elapsed phase, live
quality or connection permission. OPC UA bad-quality injection remains a separate
protocol-specific option; it is not translated into fake Modbus quality codes.

## Runtime Lifecycle

Server state and generator state are independent. Start service validates the
profile and exposes its initial values, with all dynamic rules Ready. Only Start
simulation or Start selected begins changes. Static points are not scheduled.

| Generator state | Meaning and allowed actions |
| --- | --- |
| Ready | Initial state; Start, Set value or Reset |
| Running | Scheduled updates; Pause or Stop service |
| Paused | No new generator updates; Resume, Set value or Reset |
| Completed | Finite rule finished; Reset before another Start |
| Faulted | Update failed or outcome is uncertain; show details and require explicit recovery/reset |

- Start establishes the initial value, then starts the rule clock. The UI must
  warn that starting overwrites any intervening manual/client value.
- Pause freezes logical elapsed time. Its acknowledgment means no earlier
  generator update remains in flight. Resume preserves phase; the next generated
  value derives from the saved rule, not a manually substituted value.
- Set value requires a non-Running point. It changes only the live model, without
  changing initial value, saved rules or phase. Resume explicitly warns that the
  next generated value can replace the manually set value.
- Reset requires a non-Running point, applies the saved initial value, clears
  phase and returns Ready. It does not start generation.
- Stop service cancels generation, drains or conclusively terminates outstanding
  updates, closes the server and waits for resource release.
- Closing the client connection does not stop its separately owned local server.
  Application shutdown/workspace replacement stops owned services as today.
- Restart restores definitions only. Servers remain stopped; generators do not
  resume, even if they were Running when the application closed.

### Scheduling and Failure Semantics

Use one monotonic-clock loop per service, not one timer/task per point. Track
logical sample ordinal from elapsed active time. If delayed, evaluate only the
latest due ordinal and count skipped emissions; do not enqueue catch-up bursts.
Pause excludes paused time. Tests inject elapsed time into the pure evaluator.

Initial budgets: at most 256 active generated points per service, 64 sequence
entries per point and 32 queued control commands. Snapshot delivery is at most
4 Hz while the live panel is visible. Keep protocol-specific lower limits, bound
value previews, and record throughput before considering higher capacities.
Process due targets in fair bounded chunks, checking stop/control admission
between updates. Large integer ordinals must be evaluated without per-missed-tick
loops. No claim is made that these limits imply deterministic real-time delivery.

Local adapter updates have a bounded deadline, initially two seconds. A definitive
per-point failure faults that point while healthy points continue. A service or
worker failure stops all its generators. A timed-out operation is not retried.
If the adapter cannot establish whether an update can still finish, report an
unknown outcome and require service teardown before Reset/Resume. Do not falsely
acknowledge Pause or leak a detached update task.

Commands and snapshots carry a fresh service-instance ID, definition revision
and run revision. Endpoint/address-based IDs alone are insufficient after restart.
Reject commands for stale instances/revisions and ignore stale GUI deliveries.
Batch actions return per-point results; they do not promise cross-point atomicity.
Validate all requested targets before applying a batch, then report partial
application failures without pretending to roll back already applied values.

## Local Updates, Client Writes and Observability

Simulation updates only the owned local server model. They never issue client
writes to an external PLC or route through the GUI's current remote connection.
Network ReadOnly access and permission to modify a fixture locally are separate.
For example, simulated Modbus input registers may change locally while network
writes remain forbidden. Do not temporarily unlock upstream access controls.

First-release conflict policy is explicit: while a generator runs, a supported
external client write may succeed, but the next generated sample may overwrite
it. Display this rule beside Running status. Do not promise write rejection or
pause-on-write unless a later separately qualified public hook implements it.
Manual GUI updates require Pause, avoiding an immediate unnoticed overwrite.

Expose Initial, Observed current and Last applied as distinct concepts. When an
adapter cannot safely inspect current state, show Last applied rather than label
it Current. Client writes can make Last applied differ from actual server state.
Include last successful apply time, rule state, error, skipped emissions and
protocol-native quality where available. Unavailable/stale metadata is explicit.

Native notifications are an admission criterion: OPC UA data-change delivery,
BACnet COV thresholds/leases and IEC104 spontaneous updates must be exercised by
a real subscriber. Updating a local object without notification is not enough
to advertise subscription simulation. Modbus/PLC clients continue to poll; no
fake push capability is added.

## IPC and Adapter Boundary

Proposed typed commands, separate from remote client `Execute` operations:

```text
GetSimulationCapabilities(protocol)
GetSimulationSnapshot(instance_id, after_revision)
ControlSimulation(instance_id, definition_revision, run_revision,
                  point_ids, action: Start | Pause | Resume | Reset)
SetSimulationValue(instance_id, definition_revision, run_revision,
                   point_id, typed_value)
```

These names are illustrative, not an existing API. Reuse existing Start/Stop
Simulator commands, adding a unique instance identity to start results. Each
control reply includes admitted targets, per-point results and the resulting
revision. Unknown instance, unsupported action, busy queue and invalid type are
explicit errors; no implicit service start or fallback protocol operation.

The Rustman-owned target port supports point validation, local apply and optional
observed-value snapshots. Capabilities cover supported scalar types, modes,
minimum interval, current-value visibility, bounded cancellation and native
notification behavior. Keep this a narrow service port, not a plugin framework.

The daemon snapshots the service handle before awaiting work; it must not retain
the global registry lock across an adapter update or server shutdown. Control
results are ordered and reliable; replaceable live snapshots may be coalesced.
Record lifecycle/errors and aggregate counters rather than one unbounded log
entry per generated sample. Existing protocol traffic logs keep their own limits.

## GUI and Persistence

Keep Industrial Services > protocol as the only service configuration location.
Do not duplicate this editor in client Point lists or Browse / Monitor.

Reuse the existing point-table/editor structure with two compact views:

- Definitions: name, target, type, initial value, client access and rule summary.
  Selecting a row opens the existing bounded editor with an optional Simulation
  section. Mode-specific fields appear only when applicable.
- Live values: point, observed/last-applied value, rule state, last update, native
  quality and error Details. Toolbar contains Start selected/all, Pause, Resume
  and Reset. Set value is a selected-row action, disabled while Running.

Keep server Start/Stop separate and visible. Show counts of Ready/Running/Paused/
Faulted points; avoid an extra large status card or another permanent sidebar.
Use GPUI Kit Table, Select, Input, NumberInput where suitable, Checkbox, Button,
DropdownMenu and bounded dialogs. Keep tables virtualized, toolbars wrapping and
forms scrollable at 1120 x 720.

Definitions are immutable for a running server instance in the first release.
Stop the service before changing addresses, initial values or rules. Save stores
definitions through the existing Turso GUI session repository, never current
values, run state or subscription handles. Duplicate creates fresh local IDs
and copies definitions only. CSV exchange remains a later task; JSON should
eventually preserve the typed rules without embedding runtime state.

The project does not require legacy compatibility. Replace protocol-wide legacy
periodic controls as each adapter migrates, update owned fixtures/documents, and
reject unsupported legacy dynamic settings explicitly rather than run two update
engines or silently turn them into static behavior. Do not reset unrelated saved
profiles or modify the daily workspace during development/acceptance.
