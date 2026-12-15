# Siemens S7Comm

Rustman IoT implements Siemens S7 communication as an independent, pure-Rust protocol crate. The
client uses the MIT-licensed `rust7` crate, while the local PLC simulator adapts the MIT-licensed
`rs-snap7` server and its `snap7-proto` codecs. No Siemens SDK, native Snap7 library, C/C++ binding,
or FFI is used.

## Connection

The default TCP port is `102`. Endpoints accept these options:

- `rack`: PLC rack, default `0`.
- `slot`: CPU slot, default `2` for S7-300 style connections.
- `connection_type`: `1` for PG, `2` for OP, or `3` for basic S7 connections.
- `timeout`: the shared connect, read, and write timeout in milliseconds.

S7-1200 and S7-1500 devices normally use rack `0`, slot `0`. S7-300 devices normally use rack `0`,
slot `2`.

## Targets

Both common Siemens notation and structured targets are accepted:

| Target | Meaning | Inferred type |
| --- | --- | --- |
| `DB1.DBX0.0` | DB 1, byte 0, bit 0 | bool |
| `DB1.DBB1` | DB 1, byte 1 | byte |
| `DB1.DBW2` | DB 1, byte 2 | uint16 |
| `DB1.DBD4` | DB 1, byte 4 | uint32 |
| `M0.1` | marker byte 0, bit 1 | bool |
| `MB1`, `MW2`, `MD4` | marker byte/word/dword | byte/uint16/uint32 |
| `IB1`, `IW2`, `ID4` | process input byte/word/dword | byte/uint16/uint32 |
| `QB1`, `QW2`, `QD4` | process output byte/word/dword | byte/uint16/uint32 |
| `db:1:4:real` | DB 1, byte 4 | float32 |
| `markers:0:bool:1` | marker byte 0, bit 1 | bool |

The `data_type` operation option may override the inferred type. Supported values are `bool`,
`byte`, `uint16`, `int16`, `uint32`, `int32`, `float32`, `float64`, and `bytes`. Numeric values use
Siemens big-endian byte order. Read `quantity` is an element count, except for `bytes`, where it is
a byte count.

## Local PLC Simulator

Start a standalone simulator with:

```bash
cargo run -p rustman-iot-sim -- siemens-s7 --bind 127.0.0.1:0
```

The process prints a JSON readiness record containing the assigned endpoint and sample addresses.
The deterministic memory map includes:

- `DB1.DBX0.0 = true`
- `DB1.DBB1 = 42`
- `DB1.DBW2 = 1234`
- `DB1.DBD4 = 21.5` when read as `real`
- `DB1.DBD8 = 100`
- `DB1.DBD12 = -900` when read as `int32`
- `M0.1 = true`
- writable process outputs and read-only process inputs

The simulator supports S7Comm `ReadVar`, `WriteVar`, multi-area storage, bit-preserving writes, the
ISO-on-TCP handshake, setup communication, basic SZL responses, CPU status, and clock requests.

## PLC Requirements and Limits

- S7-1200 and S7-1500 PLCs must allow PUT/GET communication from a remote partner.
- Data blocks must use standard, non-optimized access for absolute DB addresses.
- This phase targets classic S7Comm. S7CommPlus symbolic access, optimized DB access, block upload,
  and engineering functions are intentionally outside the current scope.
- Hardware acceptance tests remain opt-in because they require an actual configured PLC.

See `THIRD_PARTY_NOTICES.md` for the adapted simulator source and licenses.
