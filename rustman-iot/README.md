# Rustman IoT

Rustman IoT is the standalone, pure Rust industrial protocol backend for Rustman.
It does not depend on GPUI and can be built, tested, and deployed independently.

## Design rules

- Use Rust protocol implementations only. Native vendor SDKs and foreign protocol
  stacks are not allowed. Standard OS bindings remain necessary for networking
  and serial devices: reviewed `io-kit-sys` 0.4.1 contains Rust declarations and
  links the system macOS IOKit framework, not a bundled C/C++ implementation.
- Deliver a deterministic local simulator with every protocol client.
- Keep protocol codecs and domain types shared by clients and simulators.
- Expose timeouts, cancellation, structured errors, and raw protocol diagnostics.
- Expose bounded, cursor-readable simulator traffic events across the process boundary.
- Integrate unmodified upstream Rust crates through supported public APIs; do not
  maintain patched or copied protocol stacks. Qualify capabilities separately so
  useful experimental basic workflows need not wait for complete conformance.

## Workspace

- `rustman-iot-api`: stable backend command and value types.
- `rustman-iot-client`: typed JSON-lines client for embedding or launching the backend.
- `rustman-iot-runtime`: protocol connector registry and session execution boundary.
- `rustman-iot-simulator`: simulator lifecycle and deterministic fault scenarios.
- `rustman-protocol-modbus`: Modbus TCP/RTU clients and local simulators sharing register models.
- `rustman-protocol-opcua`: OPC UA client and local simulator.
- `rustman-protocol-ethernet-ip`: Logix EtherNet/IP client and local PLC simulator.
- `rustman-protocol-bacnet`: BACnet/IP property client and local BACnet device simulator.
- `rustman-protocol-iec104`: experimental read-only IEC 104 client and loopback RTU station.
- `rustman-protocol-s7`: Siemens S7Comm client and local PLC simulator.
- `rustman-protocol-fins`: Omron FINS/TCP client and local PLC simulator.
- `rustman-protocol-mc`: Mitsubishi MC/SLMP Binary 3E/4E client and local PLC simulator.
- `rustman-iot-sim`: standalone simulator command-line application.
- `rustman-iotd`: standalone backend process launched by the Rustman desktop.

## Verification

IEC 104 is available through the daemon and the desktop IoT / Local Services
workspaces. It supports global interrogation and single-point, scaled-int16 and
float32 telemetry, with explicit CA:IOA configuration for local points. It is
limited to trusted labs, not certified interoperability or unattended production
use. See the [IEC 104 capability matrix](../docs/capabilities.md#iec-104) for details on telemetry, direct controls and limitations.

RTU uses `tokio-modbus` and `tokio-serial` with optional libudev disabled.
Use the desktop Modbus TCP/RTU button group to switch the inline configuration
form. RTU exposes device, baud, parity and stop bits; unit and timeout stay shared.
Switching retains both transport drafts. Local Services has independent settings and
uses the existing device/register tables. Client and simulator require opposite
serial endpoints, not two owners of the same device. Broadcast and RS-485
direction control are not implemented. Hardware timing remains unverified.
On macOS, in-process tests attach upstream-created pseudo terminals directly.
Socat tests use explicit Virtual PTY mode with parity None and one stop bit; the
shared Rust driver skips the unsupported IOSSIOSPEED baud ioctl for verified PTYs.
Run `bash scripts/rustman/verify-serial.sh` from the repository root for raw serial
and RTU socat acceptance. No physical framing/baud claim is made for a PTY.
OS lock release, actual PTY frames, duplex timeout/cancel and session closure
are tested separately. Serial drain behavior follows the upstream OS driver;
these tests are not a guarantee against a blocked physical driver.

```bash
cargo test --workspace
./scripts/check-pure-rust.sh
cargo test -p rustman-iotd --test process_boundary
cargo run -p rustman-iot-sim -- modbus --bind 127.0.0.1:0
cargo run -p rustman-iot-sim -- opc-ua --bind 127.0.0.1:0
cargo run -p rustman-iot-sim -- ethernet-ip --bind 127.0.0.1:0
cargo run -p rustman-iot-sim -- bacnet-ip --bind 127.0.0.1:0
cargo run -p rustman-iot-sim -- siemens-s7 --bind 127.0.0.1:0
cargo run -p rustman-iot-sim -- omron-fins --bind 127.0.0.1:0
cargo run -p rustman-iot-sim -- mitsubishi-mc --bind 127.0.0.1:0
```
