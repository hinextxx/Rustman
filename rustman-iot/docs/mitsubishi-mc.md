# Mitsubishi MC / SLMP

`rustman-protocol-mc` is the standalone Mitsubishi PLC backend. It uses the MIT-licensed,
pure-Rust `plc-comm-slmp` crate for the client and a Rustman-owned deterministic simulator for
local development and protocol testing.

## Supported transport and frames

- TCP transport.
- Binary 3E frames for built-in QnU, QnUDV, L, and iQ-F profiles.
- Binary 4E frames for iQ-R/iQ-L/MX profiles and compatible Ethernet modules.
- Legacy four-byte and iQ-R six-byte device specifications.
- Batch bit and word reads and writes through MC commands `0x0401` and `0x1401`.

The default connection profile is `melsec:qnu`, which uses Binary 3E. Set endpoint option
`plc_profile` to a canonical `plc-comm-slmp` profile or one of the convenience aliases below:

| Alias | Frame | Compatibility |
| --- | --- | --- |
| `qnu` | 3E | Legacy |
| `qnu-4e` | 4E | Legacy |
| `qnudv` | 3E | Legacy |
| `qnudv-4e` | 4E | Legacy |
| `iq-f` | 3E | Legacy |
| `iq-r` | 4E | iQ-R |
| `iq-l` | 4E | iQ-R |

The optional `frame` value (`3E` or `4E`) is validated against the selected PLC profile instead
of silently constructing an incompatible request.

## Routing options

Endpoint options accept decimal values or `0x`-prefixed hexadecimal values:

- `network` defaults to `0`.
- `station` defaults to `255`.
- `module_io` defaults to `0x03FF` (own station).
- `multidrop` defaults to `0`.
- `monitoring_timer` defaults to `0x0010`.

## Addresses and values

Address parsing and profile validation come from `plc-comm-slmp`. Common addresses include `D100`,
`M10`, `X1A`, `Y20`, `W10`, `R50`, `ZR100`, `SD0`, and `SM0`. X, Y, B, W, SB, SW, DX, and DY use
hexadecimal numbering for the profiles where Mitsubishi defines them that way.

Supported Rustman data types are `bool`, `uint16`, `int16`, `uint32`, `int32`, `uint64`, `int64`,
`float32`, `float64`, and `bytes`. Multiword values use Mitsubishi's low-word-first order. A read
quantity counts typed values; for `bytes`, it counts 16-bit words.

## Deterministic simulator

The local simulator accepts Binary 3E and 4E clients on the same TCP port. It supports both legacy
and iQ-R device specifications, preserves request routing and 4E serial numbers in responses, and
shares memory across clients.

Initial values:

| Address | Type | Value |
| --- | --- | --- |
| `D100` | `uint16` | `1234` |
| `D102` | `uint32` | `0x11223344` |
| `D104` | `float32` | `21.5` |
| `W10` | `uint16` | `0xCAFE` |
| `M0..M2` | `bool` | `true, false, true` |
| `X10` | `bool` | `true` |

Run it independently:

```bash
cargo run -p rustman-iot-sim -- mitsubishi-mc --bind 127.0.0.1:0
```

The simulator is intended for deterministic development and automated tests, not for simulating
an entire PLC CPU or safety controller.

## Sources

- Mitsubishi Electric, *SLMP Reference Manual*: https://www.mitsubishielectric.com/dl/fa/document/manual/plc/sh080956eng/sh080956engl.pdf
- `plc-comm-slmp`: https://github.com/fa-yoshinobu/plc-comm-slmp-rust
- IoTClient Mitsubishi client and QnA-3E server: https://github.com/zhaopeiym/IoTClient
