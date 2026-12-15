# Third-Party Notices

## DL/T 645 codec and dictionary

The experimental DL/T 645-2007 client and meter fixture use unchanged public
codec APIs from https://github.com/zerojacks/protocol-parser at revision
`8d67b7d3671ee46ccbfcc8b2c9221bf85bb409b7`:

- `dlt645-2007` 0.1.0 and `proto-common` 0.1.0 declare MIT.
- Their dictionary dependencies `spec-engine` / `spec-compiler` 0.2.0 come from
  https://github.com/zerojacks/spec-engine at the lockfile revision
  `60b5798fe115182841f90a6b6346100edf3b511e` and declare MIT.
- The upstream Git endpoints are unavailable. Cargo uses byte-identical files
  from these revisions under [third_party](../third_party) via source replacement.
  The two original workspace manifests, crate manifests, build script, source
  files and dictionary inputs are unchanged. The lockfiles retain the Git IDs.
- See the [spec-engine MIT license](../third_party/spec-engine/LICENSE).
  The protocol-parser checkout lacks a standalone license file. Rustman
  includes a [supplementary MIT notice](Protocol-Parser-MIT.txt) with the
  declared authors of both crates. Retain both texts in every distribution.

Rustman owns transport supervision, typed models, fixture data and GUI policy,
not framing, checksums or the protocol dictionary. Source identity and admitted
capabilities are documented in `qualification/dlt645/README.md`.

## iec104

The experimental IEC104 client and loopback local station use the unmodified
pure-Rust `iec104` registry release through its public APIs:

- Project: https://github.com/mzaniolo/iec104
- Crate: https://crates.io/crates/iec104/0.5.1
- Version: 0.5.1
- License: MIT

Optional TLS dependencies are disabled. Rustman owns session lifecycle,
validation, typed snapshots and GUI policy, not the upstream protocol stack.
The read-only basic profile and known upstream limitations are documented in
`../docs/capabilities.md#iec-104`; full IEC104 conformance is not claimed.

## rs-snap7

The Siemens S7 local simulator in `rustman-protocol-s7` adapts code from the
MIT-licensed `snap7-server` crate in the rs-snap7 project:

- Project: https://github.com/cool0looc/rs-snap7
- Crate: `snap7-server` 0.1.7
- License: MIT

The adapted server uses the separately published MIT-licensed `snap7-proto`
crate instead of `snap7-client`, keeping the Rustman IoT dependency graph free
of native build dependencies.

## rust7

The Siemens S7 client uses the pure-Rust `rust7` crate under its MIT license:

- Project: https://github.com/davenardella/rust7
- Crate: https://crates.io/crates/rust7
- Version: 0.1.2

## IoTClient

The pure-Rust Omron FINS/TCP implementation uses the MIT-licensed IoTClient project as a behavioral
reference for node negotiation, memory-area codes, address notation, and the deterministic local
server workflow:

- Project: https://github.com/zhaopeiym/IoTClient
- Referenced components: `OmronFinsClient` and `OmronFinsServer`
- License: MIT

Rustman does not compile, link, or ship the C# implementation.

## plc-comm-slmp

The Mitsubishi MC client uses the safe, pure-Rust `plc-comm-slmp` crate under its MIT license:

- Project: https://github.com/fa-yoshinobu/plc-comm-slmp-rust
- Crate: https://crates.io/crates/plc-comm-slmp
- Version: 5.1.2

The dependency provides Binary 3E/4E framing, MELSEC PLC profiles, address validation, and typed
device access. It does not use native vendor SDKs, C/C++ code, or FFI.

IoTClient is also used as a behavioral reference for the Mitsubishi QnA-3E local-server workflow.
Rustman does not compile, link, or ship its C# implementation.
