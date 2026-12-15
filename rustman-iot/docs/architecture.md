# Industrial Protocol Architecture

## Boundaries

The industrial backend is an independent Rust workspace. The Rustman desktop
consumes it through a small process-safe client API; network and industrial
protocol implementations remain isolated from the GUI.

Protocol crates own protocol-specific validation and wire behavior. The runtime owns connector
registration and session execution. Simulator infrastructure owns lifecycle, readiness, and
fault scheduling but does not understand protocol frames.

`rustman-iotd` exposes the runtime through a versionable JSON-lines process boundary. Consumers
use `rustman-iot-client`, so the Rustman GUI does not link protocol implementations or inherit
their dependency graph.

## Simulator observability

Each running simulator owns a bounded event log with monotonic sequence numbers. Consumers query
events with `ListSimulatorEvents` and an `after_sequence` cursor, so slow readers can catch up
without consuming events needed by another reader. The desktop polls this boundary and renders
connection, request, response, error, target, value, peer, timestamp, and raw-frame details in the
shared protocol log.

Frame-level capture is available for Modbus TCP, EtherNet/IP, Omron FINS, and Mitsubishi MC. The
Siemens S7 adapter reports typed data-store reads and writes. OPC UA and BACnet/IP continue to use
their upstream server implementations; their client-side diagnostics remain visible while server
hooks are evaluated upstream rather than duplicating those protocol stacks locally.

## Failure contract

Backend failures retain a stable category across the JSON-lines process boundary. Invalid profile
targets, point values, and protocol options are `InvalidRequest`; missing sessions and simulators
keep their dedicated categories; connection, operation, and timeout failures remain distinct; and
listener or upstream server failures are `Internal`. `rustman-iot-client` preserves both the
failure kind and message so application layers can present actionable validation without parsing
display strings.

## Protocol delivery contract

Each protocol is complete only when it provides:

1. A pure Rust client with explicit timeout and cancellation behavior.
2. A deterministic local simulator using the same protocol types or codec as the client.
3. Golden-frame or upstream conformance tests for wire behavior.
4. Client-to-simulator acceptance tests for supported operations.
5. Malformed input and fault-injection coverage.
6. Raw diagnostics suitable for the GUI protocol log.
7. An opt-in hardware acceptance suite where real hardware is available.

## Dependency policy

The workspace rejects packages with Cargo `links` metadata and native `-sys` packages.
Generated platform metadata and Rust platform declarations such as `windows-sys`,
`linux-raw-sys`, and `core-foundation-sys` are allowed because they do not compile or bundle a
native protocol implementation. This prevents accidental native SDK linkage while still allowing
Rust crates to use operating-system APIs through established runtime crates.

## Implemented protocols

- Modbus TCP uses `tokio-modbus` for the client and server boundary.
- OPC UA uses `async-opcua` with its pure Rust client and server features.
- EtherNet/IP uses `rust-ethernet-ip` with default features disabled. The local PLC simulator is
  adapted from that project's MIT-licensed simulator and carries its upstream license notice.
- BACnet/IP uses the pure Rust `rusty-bacnet` crates for client, server, object database, services,
  and encoding. The local simulator is a complete BACnet/IP device exposed through the same stack.
- Siemens S7 uses the safe, synchronous `rust7` client behind dedicated Tokio blocking tasks. The
  local PLC simulator adapts the MIT-licensed `rs-snap7` server and uses `snap7-proto` codecs without
  depending on native Snap7 or any C/C++ runtime.
- Omron FINS implements the FINS/TCP node negotiation and memory-area commands directly in safe
  asynchronous Rust. Its behavior and address notation follow the Omron protocol manuals and the
  MIT-licensed IoTClient implementation; no native library or FFI is used.
- Mitsubishi MC uses the safe, pure-Rust `plc-comm-slmp` client for profile-aware Binary 3E/4E TCP
  communication. Rustman owns only the backend adapter and deterministic local simulator. The
  simulator follows Mitsubishi's SLMP frame specification and IoTClient's local-server workflow.

## Completion matrix

| Protocol | Client | Local simulator | Configured data | Server observability |
| --- | --- | --- | --- | --- |
| Modbus TCP | Complete | Complete | Devices and points | Raw request/response frames |
| OPC UA | Complete | Complete | Writable nodes | Client diagnostics |
| EtherNet/IP | Complete | Complete | Logix tags | Raw request/response frames |
| BACnet/IP | Complete | Complete | BACnet objects | Client diagnostics |
| Siemens S7 | Complete | Complete | PLC memory areas | Typed read/write events |
| Omron FINS | Complete | Complete | PLC memory areas | Raw request/response frames |
| Mitsubishi MC | Complete | Complete | MELSEC devices | Raw request/response frames |

“Complete” here means the repository's local delivery contract is covered. Hardware-specific
interoperability remains an opt-in acceptance concern because no physical PLC or controller is
required by the deterministic test suite.
