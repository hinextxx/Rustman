# Industrial Point Lists

## Workflow

Open **IoT**, select Modbus, Siemens S7, EtherNet/IP, Omron FINS or Mitsubishi MC,
and connect using the existing transport configuration. Select **Point lists**.
TCP and RTU lists are separate; switching transport never silently retargets a list.

1. Choose **New list**, give it a name and a polling interval (100-60000 ms).
2. Enter a point name, target, type and count. **Apply point** adds or replaces
   the local definition. The table checkbox enables the point for reads.
3. Choose **Read once** or **Start polling**. The virtualized table shows decoded
   values and per-point errors. **Details** reveals the full error message, not just
   its truncated table label. **Raw / Time** reveals raw samples and the local
   receive timestamp; **Values** returns to the main columns. A completed read is
   labeled Snapshot / not polling, rather than implying a live subscription.
4. **Stop polling** immediately invalidates the run in the UI. An exchange
   already on the wire is drained, not aborted, to preserve JSON-lines framing.
   No further reads are sent by that run. Retained values are marked stale.
5. **Save** persists definitions through the existing Turso GUI session repository.
   Restart loads definitions only: no connection, polling intent or live samples.

There are at most 16 lists in a workspace, with 128 points per list. One list
polls at a time on the active industrial connection. Editing/enabling/removing
points requires stopping the run first. Switching list/protocol stops its run.
An unfinished point editor is not saved: apply it before saving the list.
In compact windows the editor scrolls independently so the table retains visible
rows. Switching to a protocol without lists clears the previous protocol's labels.

## Client Definition Exchange

The Search field filters by name, target, type or unit without changing enabled
flags. Select checkboxes are separate from Enabled checkboxes. Select visible
adds/removes only currently visible IDs; the selected count includes hidden
points. Enable, Disable, Copy points and Delete selected apply to all selected
IDs, including hidden ones. Copies get new identities and never start reads.
Copy list creates a separate inactive list. Deleting a point or entire list
requires confirmation; changing list, selection, workspace or acquisition state
invalidates a pending confirmation. Cancel changes nothing. Stop acquisition
and apply/close the editor before bulk actions. Save remains explicit.

**Import**, **CSV** and **JSON** exchange client definitions independently of any
service. Apply the point editor and stop acquisition first. Export captures the
selected list's applied rows, list name and polling interval; no endpoint, local
identity, sample, trend, credentials or running intent is included.

Import accepts a current `rustman.client-point-list` document for the selected
protocol. It previews up to eight rows and creates a new inactive list with fresh
list/point IDs after confirmation. Existing lists remain untouched; name collisions
receive a numeric suffix. Save explicitly to persist. Opening a preview, importing
or reopening a saved list never connects, reads, polls or writes.

CSV has one row per point and repeats the list metadata. Required headers are:

`kind,version,protocol,list_name,interval_ms,name,enabled,target,count,data_type,unit,address_base,byte_swap,word_order,scale,offset`

CSV quoting preserves embedded commas, quotes and newlines. JSON preserves the
same typed fields. Files are limited to 2 MiB, lists to 128 points and workspaces
to 16 lists. Both formats reject inconsistent metadata, unknown fields, invalid
definitions and unsupported protocols before admission. Service point documents
are not silently converted. TCP/RTU lists remain distinct.

File reads and decoding run off the UI thread. Workspace, selected list, protocol,
form or acquisition changes invalidate an outstanding import. Cancel changes no
definitions. Addresses still require the unchanged protocol adapter's validation
when used; import is not a device-discovery or interoperability check.

## Modbus Interpretation

- Targets are `holding:0`, `input:0`, `coil:0` or `discrete:0`.
- The address convention is an explicit zero-based or one-based **offset**.
  `holding:1` with One-based offset reads wire address zero. `40001` is not
  automatically interpreted as a holding-register reference.
- Unit selection is per point. RTU accepts units 1-247, never broadcast reads.
  Ordinary single-operation reads restore the connection's configured default unit.
- Count means decoded values. A count of two float32 values reads four registers.
  Numeric register types are uint/int 16/32/64 and float32/64; bit areas use bool.
- Low word first reverses register order within a value. Swap register bytes
  swaps bytes inside each register. Raw values remain unchanged.
- Optional display scaling is `decoded * scale + offset`. It never changes raw
  register writes. Scaling large 64-bit integers uses floating-point arithmetic.

Compatible adjacent points are coalesced in list order, up to 125 registers or
2000 bits. Disabled points, invalid definitions, address gaps and unit changes
are barriers. A non-transport failure of a combined read falls back to individual
reads so a bad address does not hide healthy neighbors. RTU failures close the
session rather than reusing a possibly delayed reply.

## PLC Semantics

S7, EtherNet/IP, FINS and MC reuse their existing Rust adapters. Reads are
sequential, **not an atomic device snapshot**. Adapter limits still apply.
EtherNet/IP reads one tag per point; use an array tag for arrays. FINS word order
is translated to the adapter's ABCD/CDAB options, not confused with byte order.
The raw column for PLCs is the adapter-returned typed value, not a captured frame.

## Deliberate Writes

Open a point's **Edit** action, enter a raw JSON scalar/array and choose
**Preview write**. Inspect protocol, target, unit, type and raw value, then choose
**Confirm write**. Previewing sends no traffic. Input is frozen while a preview
is awaiting confirmation; dismiss it to edit. Modbus read-only areas, invalid
element types/counts and oversized writes are rejected locally.

Writes are sent once, never automatically retried. Optional read-back distinguishes
acknowledgment, matching stored data, mismatch and verification failure. None of
these establishes physical actuation. Write outcomes remain inspectable in the
current Protocol Log after the toast disappears; the log is not a persisted audit
archive. A failed/uncertain write requires deliberate
inspection and reconnect, not an automatic replay.

## Scheduling and Boundaries

`rustman-iot-application` owns validation, planning, decoding, write previews and
bounded polling policy. It has no GPUI or production protocol-library dependencies.
The existing industrial worker executes one planned exchange per turn through
`rustman-iotd`; adapters retain wire ownership. Polling skips missed periods and
does not queue catch-up cycles. Full latest-value snapshots are coalesced under
UI backpressure. Run/list identities reject cancelled and obsolete updates.

Receive times are host times, not device source timestamps. Values are marked
stale after stop/disconnect, on errors, or while polling when the latest attempt
is older than twice the configured interval (minimum one second). A read failure
retains the previous raw/decoded value explicitly marked stale; its receive time
records the failed attempt. Live samples are bounded to 64 KiB per point response.
No automatic reconnect or write replay is implemented by point lists.
