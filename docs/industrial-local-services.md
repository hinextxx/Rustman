# Industrial Services

Rustman provides deterministic local simulators for Modbus TCP, OPC UA, EtherNet/IP, BACnet/IP,
Siemens S7, Omron FINS, and Mitsubishi MC. The desktop keeps simulator configuration separate from
runtime state: profiles and data points are persisted in the workspace's Turso-backed native GUI
session, while running processes, connections, and traffic logs remain ephemeral.

This guide describes the profile/point-table simulators listed below. The sidebar
now separates Network Services and Industrial Services; there is no Local Services
parent page or service-to-client configuration handoff. Experimental SNMP uses
independent read-only agent and notification workspaces with different bounds;
see [SNMP workflows](snmp-workflows.md). Do not apply the scalar-write contract
below to a read-only protocol or to notification delivery.

## Profiles

Each protocol starts with a safe loopback-only default profile. A profile contains:

- the protocol-specific bind address and server options;
- the device and data-point model;
- point access and enabled state.

The Industrial Services profile toolbar supports creating, renaming, duplicating, deleting,
and resetting profiles. Starting a simulator locks its profile and data model until the simulator is
stopped, which prevents the editor from diverging from the running backend.

Profile JSON can be exported to or imported from the clipboard. Imports are accepted only for the
currently selected protocol, receive a new identity, and validate every point before becoming part
of the workspace.

## Point Definition Workflows

The left table checkbox selects a point for bulk operations; clicking a row only
focuses its editor. Header selection and **Selected actions** support arbitrary
ID-based selections. Switching profiles clears selection. Selection itself is
not saved. These checkboxes do not enable or disable a simulator point.

- **Edit selected points** changes only opted-in fields: enabled state and
  device/unit. The application validates the complete candidate table, including
  disabled/unselected rows, before applying any change. Validation errors remain
  in the dialog. Protocol adapters still validate address semantics at startup.
- **Duplicate selected points** preserves addresses and simulation rules but
  assigns fresh IDs/names and disables the copies. Review addresses before enabling.
- **Delete selected points** previews the explicit selection and requires
  confirmation. Cancel changes nothing; deleting every definition is supported.
- Add, duplicate and import share the 256-definition limit, including disabled rows.
  Mutations require the simulator to be stopped. Delayed confirmations reject
  changed workspaces, profiles and point definitions.

The point-table menu exports the whole table, selected points or a protocol
template as CSV or JSON. Both formats preserve editable values, access flags and
simulation rules. Import appends definitions with fresh IDs after a preview;
it never replaces existing rows or sends device writes. Inputs are limited to
2 MiB and 256 rows before validation, with row-specific errors. Exact repeated
device/target pairs produce warnings; this is not address-overlap analysis.
File reads/decoding run off the UI thread. Workspace/profile changes during the
picker, file read or confirmation invalidate the action.

Definitions use the existing Turso GUI session save path. Live values,
connections and running intent are not restored on restart.

## Runtime Diagnostics

Client Diagnostics and Service Traffic retain independent bounded logs, scroll
positions and clear actions. A service failure does not stop client polling or
monitoring. Session/service epochs reject delayed events after replacement;
traffic also carries the originating service ID. Event polling uses a
monotonic cursor, and the backend bounds both retained events and raw frame sizes. This keeps long
development sessions useful without allowing the GUI or protocol daemon to grow without limit.

## Acceptance Contract

The process-boundary acceptance test launches the same `rustman-iotd` child process used by the
desktop. The seven writable simulator subsets in this table start from configured
profiles, expose seeds to real clients, accept supported writes, return updated
values, disconnect, and stop cleanly. This is a subset-specific loopback contract,
not a universal protocol capability or external-device qualification.
Modbus additionally verifies that restarting a profile restores its deterministic seed data.

| Protocol | Configured seed | Write/read | Server traffic |
| --- | --- | --- | --- |
| Modbus TCP | Yes | Yes | Request and response frames |
| OPC UA | Yes | Yes | Client diagnostics only |
| EtherNet/IP | Yes | Yes | Request and response frames |
| BACnet/IP | Yes | Yes | Client diagnostics only |
| Siemens S7 | Yes | Yes | Typed access events |
| Omron FINS | Yes | Yes | Request and response frames |
| Mitsubishi MC | Yes | Yes | Request and response frames |

Run the focused acceptance test from the repository root:

```bash
cargo test --manifest-path rustman-iot/Cargo.toml \
  -p rustman-iotd --test process_boundary
```

The test binds ephemeral loopback ports and never requires external hardware or network access.
Profile validation failures retain their `InvalidRequest` category across the daemon boundary, so
the desktop can show them as editable configuration feedback rather than an internal crash.
