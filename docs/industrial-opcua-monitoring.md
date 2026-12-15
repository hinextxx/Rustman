# OPC UA Monitoring

## Local Walkthrough

1. Open Industrial Services > OPC UA. Keep the bind address at `127.0.0.1:0`.
   Configure points and optional simulation rules, then explicitly start any
   desired value changes after starting the service.
2. Copy endpoint to inspect the actual listening address. Configure an external
   client with that address. For a loopback development check, manually enter
   its host, assigned port and path under IoT > OPC UA and click Connect.
   Client and service configuration and lifecycles are independent.
3. Open Browse / Monitor. Browse `ns=2;s=rustman` for the default local simulator.
   For other servers, start at `i=84` and use Open to navigate objects. Select
   local Variable rows and choose Add selected variables.
4. Open Group settings to rename an inactive group or configure publishing,
   sampling, queue size, discard policy and an optional absolute deadband.
   Close settings to give the live table more space.
5. Click Subscribe. Values refresh without Latest values clicks. Values and
   Metadata use the component's column-navigation API to expose wide tables.
   Failed items retain their status beside working items.
6. Disable or remove points while subscribed. Add more points and choose
   Apply / retry. Healthy monitored items keep their server-side identity.
7. Use the plus button for another group. Stop affects only the selected group.
   Save persists definitions through the workspace store.
   Restart restores definitions and enabled flags, but not live subscriptions.
8. Optionally enable Recover read-only monitoring for this application session.
   An eligible transport interruption restores only the last acknowledged active
   definitions. Cancel recovery stops future attempts; Stop excludes just the
   selected group. A submitted daemon exchange drains before cancellation finishes.

## Definition Exchange

- Import previews one independent group from JSON or CSV and appends it inactive.
  Cancel leaves existing definitions intact. Save persists the accepted import;
  neither import nor restart connects, subscribes or enables recovery.
- CSV uses `kind,version,name,publishing_ms,sampling_ms,queue_size,discard_oldest,absolute_deadband,node_id,enabled`.
  Each node row repeats identical group metadata. JSON uses kind
  `rustman.opcua-monitor-group`, version 1, and a `nodes` array with `node_id` and
  `enabled`. Empty deadband means no deadband filter. Limits: 2 MiB, 64 nodes per
  group, four groups per workspace. Duplicate names receive a local suffix.
- Exports preserve disabled nodes and supported settings, not credentials,
  endpoints, values, subscription/session IDs or running intent. This format
  does not accept client point-list or service point-table documents.
- Stop all monitoring and recovery before exchange. The file picker and preview
  fence workspace identity, session generation, selection, drafts and form edits;
  stale confirmations cannot replace newer definitions.
- Node IDs are server-specific; namespace indexes may differ between servers.
  Structural validation is offline. The unchanged upstream adapter validates
  Node ID syntax and the server resolves nodes when explicitly subscribing.

## Runtime Limits

- Maximum four active groups, 64 nodes each; definitions use the same limit.
- Publishing and sampling requests: 100-60000 ms; queue size: 1-32. The server may
  revise requested values. The table shows the revisions, not only the inputs.
- Browse pages contain at most 256 references. Load more follows server
  continuation points; the GUI displays at most 4096 references per browse target.
- Absolute deadband is validated for numeric scalars only. A local validation
  failure is labeled as such; it is not fabricated as a server status code.
  Array and percent deadbands are not enabled.
- The display coalesces latest samples, not a lossless event history. Each value
  preview is bounded to 64 KiB, 1024 values and 16 levels before presentation
  cloning/conversion. This is not an upstream decoder-allocation guarantee.
  Native status flags, including overflow, are kept.
- Recovery is off by default. With explicit opt-in, recognized transient
  connection failures permit five attempts per manual session, delayed by 500,
  1000, 2000, 4000 and 8000 ms. Successful recovery does not reset this budget.
  Unknown, authentication, certificate, configuration and worker failures stop.
- Disconnect cancels recovery and marks retained values inactive. Restart restores
  saved definitions only and leaves recovery disabled. Writes are never replayed.
- Restored groups get new session identities. Retained values stay stale until a
  new sample arrives, and per-node failures remain visible. Interruption creates
  a data gap; this feature does not recover historical samples.
- Group parameters and names cannot change while active. Stop the group first.
- Security None is suitable only for an isolated test endpoint. Existing scoped
  certificate configuration is required for Basic256Sha256/SignAndEncrypt.
  No automatic server-certificate trust is introduced by monitoring.

## Retained Value Inspection

The monitoring row menu offers **Inspect retained value...**. It opens a frozen,
read-only typed JSON view with original quality and timestamps, local receive
time, group/node/session identity and stale state. Opening the view does not read
from a device or modify subscriptions. Later samples do not change the snapshot.

Exact integer and byte values, LocalizedText and QualifiedName are presented from
upstream types. Arrays retain upstream flattened order with explicit dimensions.
Unsupported compound bodies, including unknown ExtensionObject bodies, are
labeled and never debug-formatted or decoded by Rustman. Over-budget values have
explicit limited state; stale samples retain dimensions and unsupported flags.
Complex-value writes are not qualified by this inspection feature.
