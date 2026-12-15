# Omron FINS/TCP

Rustman IoT implements Omron FINS/TCP as an independent, pure-Rust protocol crate. The client,
framing codec, memory model, and local PLC simulator use safe asynchronous Rust. No Omron SDK,
native library, C/C++ binding, or FFI is used.

The protocol behavior follows the Omron Ethernet-unit manuals and uses the MIT-licensed IoTClient
`OmronFinsClient` and `OmronFinsServer` as practical compatibility references.

## Connection

The default FINS/TCP port is `9600`. Endpoints accept these options:

- `source_node`: client node requested during FINS/TCP negotiation, default `11`.
- `destination_node`: fallback PLC node, default `1`; a negotiated server node takes precedence.
- `unit`: destination unit address, default `0` for the CPU.
- `word_order`: `ABCD`, `BADC`, `CDAB`, or `DCBA`; default `CDAB` for IoTClient compatibility.
- `timeout`: shared connect, negotiation, read, and write timeout in milliseconds.

The client performs the FINS/TCP node-address negotiation before opening the session. Every memory
operation uses a unique service ID and validates the response service ID, command, TCP error, and
FINS end code.

## Targets

IoTClient-style symbolic addresses and structured Rustman targets are accepted:

| Target | Meaning | Inferred type |
| --- | --- | --- |
| `D100` | Data Memory word 100 | uint16 |
| `CIO0.1` or `C0.1` | Core I/O word 0, bit 1 | bool |
| `W10.3` | Work word 10, bit 3 | bool |
| `H20.0` | Holding word 20, bit 0 | bool |
| `A0` | Auxiliary word 0 | uint16 |
| `E0.100` | Extended Memory bank 0, word 100 | uint16 |
| `E10.20.3` | Extended Memory bank 0x10, word 20, bit 3 | bool |
| `dm:100:int32` | Data Memory word 100 | int32 |
| `cio:0:bool:1` | Core I/O word 0, bit 1 | bool |
| `em:0:100:uint16` | Extended Memory bank 0, word 100 | uint16 |

The `data_type` operation option may override a word target's inferred type. Supported values are
`bool`, `uint16`, `int16`, `uint32`, `int32`, `uint64`, `int64`, `float32`, `float64`, and `bytes`.
Read `quantity` is a typed element count. For `bytes`, one element is one FINS word (two bytes).

## Local PLC Simulator

Start a standalone simulator with:

```bash
cargo run -p rustman-iot-sim -- omron-fins --bind 127.0.0.1:0
```

The process prints a JSON readiness record containing the assigned endpoint, server node, word
order, and deterministic sample addresses. The default memory map includes:

- `D100 = 1234` as `uint16`
- `D102 = -900` as `int32` with `CDAB` word order
- `D104 = 21.5` as `float32` with `CDAB` word order
- `D106 = 100` as `uint32` with `CDAB` word order
- `CIO0.1 = true`
- `W10.3 = true`
- `H20.0 = true`
- `A0 = 7`
- `E0.100 = 0x1234`

The simulator supports FINS/TCP node negotiation, memory-area read (`0101`), memory-area write
(`0102`), word and bit access, cross-word bit ranges, and concurrent client limits. Writes preserve
adjacent bits and are visible to every connected client.

## Current Scope

- FINS/TCP is implemented first because it matches IoTClient and common desktop PLC tooling.
- FINS/UDP can be added later behind the same target and value model.
- PLC run/stop, force set/reset, file memory, clock, and routing-table commands are outside this
  first read/write phase.
- Hardware acceptance tests remain opt-in because they require an actual configured Omron PLC.
