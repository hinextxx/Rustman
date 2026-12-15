# BACnet/IP Support

Rustman uses the pure Rust `rusty-bacnet` crates with optional features disabled. The connector
supports BACnet/IP `ReadProperty` and `WriteProperty` operations against IPv4 devices. It does not
link a native BACnet stack or vendor SDK.

## Targets and values

Targets use `object-type:instance/property`, with an optional property array index:

- `analog-value:1/present-value`
- `binary-value:1/object-name`
- `device:389001/object-list[2]`
- Numeric object and vendor property identifiers such as `128:1/512`

Writes accept an optional `data_type` operation option. Supported values are `boolean`, `unsigned`,
`signed`, `real`, `double`, `octet-string`, `character-string`, and `enumerated`. Commandable
objects also accept a `priority` option from 1 through 16.

The initial transport supports BACnet/IP over IPv4. Discovery, routing, COV subscriptions,
BACnet/SC, and multi-property operations remain outside the first backend API revision.

## Local simulator

The deterministic simulator is a standards-based BACnet/IP server with a Device object and these
writable sample objects:

- `analog-value:1` - Temperature, initially `21.5`
- `analog-value:2` - Pressure, initially `101.3`
- `binary-value:1` - Enabled, initially active
- `integer-value:1` - Counter, initially `0`
- `character-string-value:1` - Message

```bash
cargo run -p rustman-iot-sim -- bacnet-ip --bind 127.0.0.1:0 --device-instance 389001
```
