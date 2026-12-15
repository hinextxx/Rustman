# Industrial Inspection and Guarded Writes

## Boundaries

`rustman-iot-application` owns frozen comparison and write admission/sequencing.
The desktop runtime owns the current process/session, draining ordered replies,
deadlines and cancellation. GPUI Kit views own selection, drafts, confirmations
and presentation. Existing public protocol adapters perform device operations.

## Frozen Values

Use **Values** in a point list or OPC UA monitoring group to export CSV/JSON, set
an all-row baseline or compare with the previous baseline. There is one bounded,
memory-only baseline, scoped to the workspace; restart discards it. Comparison
requires the same protocol and list/group identity and uses stable row IDs.

Definition, exact typed value/raw value, status and timestamp changes are separate
flags. Added/removed rows and absent values are not converted to zero or null.
Integer strings preserve 64-bit precision; float comparison is representation
equality, not tolerance-based numerical analysis. Rename of an OPC UA group
changes its current identity and requires a new baseline.

Captures contain latest cached samples, not history or an atomic device image.
Each capture is limited to 128 rows and 8 MiB; comparison export to two capture
budgets plus bounded difference metadata. The display truncates long fields;
JSON export preserves exact captured data. Setting/comparing/exporting snapshots
never triggers a read, write or subscription.

## Sequential Writes

1. Connect independently to a peer; select 1..16 rows and stop polling/monitoring.
2. Open **Batch write / report**, including any hidden selected rows.
3. Enter explicit new scalar values. OPC UA requires an explicit type selection.
4. Preview immutable targets, units, types and values; confirm a second time.
5. Inspect each outcome in the report; export it explicitly if needed.

The first capability slice supports Modbus scalar engineering writes through the
existing type/byte-order conversion and OPC UA scalar writes through the existing
adapter. Modbus read-only/disabled points, inverse scaling, overlapping ranges,
invalid scalar bounds and oversized batches are rejected before dispatch. OPC UA
server access rights, node existence and type compatibility remain authoritative;
the server may reject a locally valid request. Advanced arrays/structures are not
enabled in this batch flow. Values are bounded to 1024 input bytes per row.

Workspace, connection revision, selection and definition scopes are checked at
preview and confirmation. The runtime checks its admitted session revision before
every operation. One in-flight worker reply is drained even if Stop is requested.
Subsequent writes stop on cancellation or the first failure. Outcomes distinguish
NotSent, InFlight, Acknowledged and Uncertain. Retired-session results must not be
presented as a trustworthy final receipt for a new session.

There is no automatic retry, rollback, read-back, reconnect replay or atomicity
claim. A failed/timed-out write can have reached the device. An acknowledgment
does not prove physical actuation. Previously acquired samples are invalidated
for presentation; obtain new values explicitly. Reports are bounded and retained
in memory until dismissed, not saved as an executable recipe.
