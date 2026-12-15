# Native Collection Exchange v1

## Boundary and Scope

The application layer owns versioned JSON, validation, preview, credential policy
and atomic import planning. The desktop controller owns bounded file I/O and one
pending preview; GUI callbacks only choose files, display summaries and submit
intents. Existing serde, native domain definitions and Turso record transactions
are reused. No new protocol, archive parser or database is introduced.

The complete scope includes all saved network requests (including root requests),
the collection tree and all workspace environments. Selective export includes only
chosen subtrees/requests, necessary structural ancestors and explicitly selected
environments. It excludes unsaved drafts, current
environment selection, local-service profiles, industrial data, network settings,
history, runtime connections and response/log data. Request references to local
files are paths only; file contents are never embedded or read during import.

## Format and Policies

- Format identifier: rustman-collections. Version: 1. Unknown fields/versions fail.
- Portable collection IDs are local integer references, not database IDs.
- Each import creates fresh collection/request/environment/entry identities.
- Reject conflicts stops on root collection or environment name collisions.
- Import as copies allocates unique root/environment names; existing records and
  open editors are never overwritten. Nested names and request definitions remain.
- Export defaults to excluding typed credentials, common credential headers,
  request-variable values and environment values. Removed value rows are disabled.
  Explicit opt-in includes available saved credentials and values.
- Neither policy is a secret scanner: URLs, bodies, query text, scripts, arbitrary
  headers and paths can contain secrets. Review before sharing. Import does not
  execute scripts, send requests or automatically select imported environments.

## Transaction and Failure Contract

Preview validates input and computes the exact transaction against a workspace
revision. Confirmation consumes that preview once and applies one optimistic record
commit. Any changed workspace invalidates the preview. There is no per-row write
loop or compensating rollback. Validation/conflict failures apply nothing; an
uncertain worker acknowledgment requires reloading and inspection, not blind retry.

JSON and transaction sizes are bounded. Files exceeding supported limits are
rejected before mutation, with explicit feedback; no silent splitting into partial
imports is allowed. Import previews contain counts, names and warnings, not values.

## v1 Limits

- UTF-8 JSON: 2 MiB before parsing and after export serialization.
- Atomic import: at most 1024 records, including the workspace revision fence,
  two records per collection, three per request, and one per environment.
- Planned record values: at most 4 MiB in total; the wire batch limit remains 8 MiB.
- Collection nesting: at most 32 levels. Combined workspace entities: at most 10000.
- Environment entries: at most 1024 per environment; names: at most 512 UTF-8 bytes.
- Ordinary record reads remain limited to 64 keys per page. Increased transaction
  capacity does not expand read pages or remove existing byte budgets.

Export selection rejects missing/duplicate identities. Descendants are expanded
before ancestors to avoid including sibling requests. The application validates
and freezes bytes from one coherent saved projection before GUI review and file
selection. A single-use preview token fences writing; cancellation discards it.
Edits after review cannot change the exported snapshot. Oversized selections fail
without silent partial output. Exports use a same-directory temporary file and
atomic rename, with owner-only permissions
on Unix. They are not encrypted or a credential-vault backup.
