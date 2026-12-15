# EtherNet/IP Support

Rustman uses `rust-ethernet-ip` with its optional FFI feature disabled. The connector supports
Logix explicit-messaging sessions, symbolic tag reads, and symbolic tag writes. Numeric writes
accept a `data_type` operation option so the caller can preserve the exact Logix scalar type.

## Supported values

- `BOOL`, `SINT`, `INT`, `DINT`, and `LINT`
- `USINT`, `UINT`, `UDINT`, and `ULINT`
- `REAL` and `LREAL`
- Logix `STRING`
- Raw UDT values with an explicit symbol id

Class 1 implicit I/O, tag discovery, subscriptions, and routed controller paths are not exposed by
the first backend API revision. The underlying library remains isolated inside the protocol crate,
so those operations can be added without changing the GUI process boundary.

## Local simulator

The deterministic simulator implements EtherNet/IP session registration and CIP Read Tag, Write
Tag, and Multiple Service Packet handling. Its framing and tag-service implementation is adapted
from the MIT-licensed simulator shipped by `rust-ethernet-ip`; the upstream license is preserved in
`crates/rustman-protocol-ethernet-ip/LICENSE.rust-ethernet-ip`.

Writable sample tags are `Counter`, `Enabled`, `Temperature`, `Pressure`, `Message`, `Counters`,
and `Samples`.

```bash
cargo run -p rustman-iot-sim -- ethernet-ip --bind 127.0.0.1:0
```
