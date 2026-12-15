# Rustman Storage

`rustman-storage` is Rustman's independent persistence service. It owns the
Turso database and exposes a small newline-delimited JSON protocol over standard
input and output. Keeping the engine in a child process prevents storage changes
from coupling the GUI to database internals. A Rust standard-library exclusive file
lock rejects a second cooperating storage owner for the same canonical database path.
The lock lives in the daemon, survives client disconnection until daemon exit, and
stays held through connection clones. Do not remove an active `.owner.lock` file.
Hard-link aliases, uncooperative old binaries, and network filesystem lock behavior
are not covered by this ownership contract.

## Workspace

- `rustman-storage-api` defines the versioned transport contract.
- `rustman-storage-core` owns schema migrations and repository operations.
- `rustman-storaged` owns the database process lifecycle.
- `simsimd-pure` replaces Turso's native SimSIMD dependency with the pure-Rust
  API subset Turso uses for dense-vector distance functions.

The Turso dependency disables default features and enables its pure-Rust crypto
backend. No Rustman storage crate contains unsafe code, a native build script, or
a foreign-function interface.

## GUI documents

- `project/workspace` stores collections, requests, environments, and the active
  environment as one versioned atomic snapshot.
- `gui/session` stores window, editor, GraphQL, realtime, and settings state.
- `gui/rest-drafts` stores unsaved REST and WebSocket request tabs.
- `gui/history` stores local request history.

On first use, the standalone desktop creates a native workspace when no data is
present. If legacy GUI documents exist, a fenced migration captures exact source
bytes, seals a separate backup, validates an isolated native target, and records
a durable activation receipt before native repositories become active. Corrupt,
unsupported, or incomplete data fails closed without resetting the source.
All subsequent CRUD, import, history, recovery, and session writes use native
Turso records and have no secondary file-persistence side effects.

The desktop creates one asynchronous client at startup and injects it into all four
repositories. Save success means acknowledgment, not queue admission. The health
response requires `protocol_version` as well as `schema_version`; older daemon
binaries are intentionally rejected. Rebuild `rustman-storaged` when updating the desktop.

## Native revisioned records

Schema version 2 adds `rustman_records`, separate from legacy `rustman_documents`.
Protocol version 3 adds bounded keyset queries; it does not change the database schema.
The additive migration preserves document bytes and does not convert or activate native workspace data.
Unknown future schemas and missing tables in an already-current schema fail rather than being reset.

- `ReadRecords` returns a consistent ordered snapshot for up to 64 distinct keys.
- `ListRecords` reads live records in one namespace in binary key order. The exclusive `after` key
  and a page size of 1 to 64 bound each query. Tombstones are omitted. A byte-limited short page
  returns its last delivered key as `next`; callers must use that cursor rather than infer completion
  from row count. Separate pages do not share a snapshot, so concurrent inserts before a cursor may
  require a fresh traversal. The client validates scope, ordering, revisions, limits, and cursor progress.
- `CommitRecords` checks all expected revisions and commits all mutations through Turso's transaction
  API. A typed conflict commits nothing; the connection remains usable.
- A missing expected revision requires an absent row. Deleted values retain a monotonically increasing
  tombstone revision so delayed writes cannot recreate an older draft.
- Limits are 512 bytes per key component, 4 MiB per value, 8 MiB raw batch/result content, and 16 MiB
  wire frames. JSON escaping also counts toward the wire limit. Revisions range from 1 to `i64::MAX`;
  the maximum revision is readable but cannot be incremented.
- A shared Tokio mutex serializes engine connection access across clones, including legacy commands.
  It does not replace database transactions; Turso owns atomicity and crash recovery.

The standalone desktop uses this API for atomic saved-definition/draft,
catalog, environment, history, session, migration-backup, and activation
changes. No automatic retry follows a lost acknowledgment. Re-read after
uncertainty; an old expected revision is rejected rather than silently
overwriting the committed record. Native payloads and structural invariants
belong to `rustman-application`, not SQL-specific GUI code.

## Development

```sh
cargo test --manifest-path rustman-storage/Cargo.toml --workspace
cargo build --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged
rustman-storage/scripts/check-pure-rust.sh
```

The daemon requires an explicit database path:

```sh
rustman-storage/target/debug/rustman-storaged --database /tmp/rustman.db
```
