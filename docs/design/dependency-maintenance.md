# Dependency maintenance contracts

## Integrator Policy

- Use unchanged published releases or explicitly qualified upstream revisions,
  documented public APIs and supported feature flags. Library manifests are
  third-party code too: editing their feature dependencies is not an exception.
- Own DTO conversion, validation, application workflows, task supervision,
  persistence and UI. Do not move a patched protocol stack into an adapter or
  rename a vendored crate to evade this boundary.
- Prefer a newer qualifying release, a supported configuration/API or another
  qualifying pure-Rust library. If none qualifies, defer the capability and
  retain a small regression reproducer; do not present mock execution as real.
- Process isolation may bound resource lifetime, but cannot repair sequence,
  acknowledgment or frame-decoding defects. Do not weaken a gate to adopt a
  dependency that fails it.
- Keep version, checksum, license, features, limitations and actual verification
  evidence.
- Qualify capabilities individually. Mark basic workflows as experimental when
  advanced features remain unverified. Document limits, disable affected actions
  and verify the supported workflow separately.

### Existing Migration Debt

These pre-existing overrides are not newly approved exceptions. Their removal
requires focused replacement testing, not deletion of working runtime features.

| Dependency | Existing override | Replacement acceptance |
| --- | --- | --- |
| `eioc 0.5.0` | TLS manifest override and a clean-close source patch in `rustman-core/third_party/eioc` | Unmodified upstream Socket.IO closure propagation, reconnect policy and pure-Rust TLS selection |
| `rumqttc 0.25.1` | TLS-provider manifest override in `rustman-core/third_party/rumqttc` | Unmodified upstream MQTT TCP/WebSocket/TLS flows with explicit provider selection |
| `simsimd` | Rustman compatibility replacement used by Turso in `rustman-storage/crates/simsimd-pure` | Supported unmodified Turso configuration without native SimSIMD, preserving storage/backup behavior |

The S7 server subtree and EtherNet/IP simulator also contain third-party-derived
implementation debt. They are frozen by the simulator source inventory; see
`simulator-upstream-boundaries.md` for pinned public-API qualification and the
reproducer. Existing basic workflows remain, but new dynamics cannot expand these
adapted implementations.
