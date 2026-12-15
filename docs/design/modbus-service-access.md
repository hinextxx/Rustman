# Modbus Service Access

Rustman owns the immutable access policy; unchanged tokio-modbus owns framing
and request decoding. TCP and RTU dispatch through the same service policy.

- Enabled ReadOnly holding/coil points deny remote single and multiple writes
  with IllegalDataAddress. A typed holding point protects its entire register
  span, not just the first address.
- Any protected-address intersection rejects the complete request before memory
  mutation. Unit and address area isolate policies. Duplicate unit assignments
  and overlapping enabled point definitions are rejected during startup.
- Disabled points do not reserve addresses. Unconfigured memory remains writable;
  this is point protection, not a default-deny network security boundary.
- Inputs/discrete inputs are read-only by protocol operation. Mask Write and
  Read/Write Multiple Registers remain unsupported (IllegalFunction).
- Local manual values and generated values bypass remote-write policy. Saved
  seeds, local runtime values and remote permissions are separate concerns.
- Definitions are immutable while running; stop, edit and restart to change ACLs.

The standalone `access_policy` example covers real loopback TCP and socat RTU,
full typed spans, crossing-range atomic rejection, last-address protection,
unit isolation, supported writes, disabled points, local generation, invalid
profiles and resource release. The Runner `scenario_writes` fixture additionally
qualifies the isolated worker and one-attempt write/readback behavior. Neither
fixture establishes external device interoperability or physical serial timing.
