# DL/T 645-2007 Qualification

This standalone workspace is not a product dependency. Run
`bash scripts/rustman/qualify-dlt645.sh` from the repository root. The runner checks
the locked source revisions and local snapshot checksums before testing public APIs.

## Selected Candidate

- `zerojacks/protocol-parser`: `8d67b7d3671ee46ccbfcc8b2c9221bf85bb409b7`.
  Public `dlt645-2007` and `proto-common` crates declare MIT.
- Mandatory `zerojacks/spec-engine`: lockfile revision
  `60b5798fe115182841f90a6b6346100edf3b511e`; its engine and compiler declare MIT.
- No source, manifest or generated dictionary is modified. A missing standalone
  license-text file is tracked notice-review debt, not a claim of license audit
  completion. Product distribution must retain the existing notice-review gate.

## Independent References

- [Tecom PM Series manual V4.3](https://www.tecom.com.tw/wp-content/uploads/2025/02/PM-310-User-Manual.pdf),
  section 6.6, printed page 22 / PDF page 25: forward active energy request and
  response for address `000000000011`, identifier `00010000`.
- [WKJay/DLT645](https://github.com/WKJay/DLT645), README: A-phase voltage request
  using wildcard address, identifier `02010100`. This C implementation is only an
  independent reference, never a Rustman dependency or binding.

Only the short functional frame literals are retained. Reference downloads and
the rendered manufacturer page remain in the external qualification directory.

## Other Screened Candidates

| Repository / revision | Screening result |
| --- | --- |
| `fdxxw/rs-dlt645` / `dc4f46e7afb0f9be28db356e41833fa05d1101d3` | No license declaration/file found; unconditional nightly `feature(test)`. Not selected; not a wire-test failure claim. |
| `lighkLife/iot-device-simulator` / `5f8de3f8f8632f5d58a84eea0ee7b44904c2765f` | Application with no discovered license grant and unconditional old OPC UA dependency. Not selected as a reusable pure-Rust library. |
| `zerojacks/meterforge` / `00e5a923637ce64a03881344f16f5755676e0699` | Application-level meter core couples SQLx SQLite persistence; follow its public parser dependency instead of importing a second application/storage stack. |
| `Gawg-AI/EnerOS-old` / `5ffde4bff93729a0e3e2090751df0f1bb846f652` | Source inspection finds checksum coverage excluding both frame-start bytes and a stub serial transport. Not selected; no compile/wire probe claimed. |
| `Gawg-AI/EnerOS` / `2a485da19ef4d1d0d78ffb6d732bfe30a846d57b` | `eneros-dlt645` explicitly exposes a spec-blocked codec and unsupported reads. No basic workflow to integrate. |

## Scope of Passing Probes

Eight probes verify request/response frames, address/identifier ordering, numeric
energy decoding, preambles, partial prefixes, concatenated frames, invalid frame
fields and simulator response encoding. They do not certify serial/TCP lifecycle,
arbitrary identifiers, every numeric format, real meters or full conformance.

The upstream address string API requires ASCII decimal input; application policy
must validate it before calling the library. Outbound payload size and response
direction/identifier correlation remain explicit adapter admission checks.
