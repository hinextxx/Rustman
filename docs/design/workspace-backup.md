# Workspace Backup and Restore

## Ownership and inventory

The application captures one selected workspace through `RecordStore::snapshot`.
The Turso owner reads every selector in one transaction. Repeated list pages,
copying a live database and reading GUI entities during rendering are not backups.

| Inventory | Record scope | Policy |
| --- | --- | --- |
| Workspace configuration | `native-workspaces`, exact workspace key | Include; external TLS files remain references only |
| Collections and membership | `native-collection/{workspace}`, `native-members/{workspace}/` prefix | Include; validate tree and membership consistency |
| Saved protocol requests | `native-request/{workspace}`, `native-request-location/{workspace}` | Include; reuse typed request validation and export credential policy |
| Environments | `native-environment/{workspace}` | Include; portable mode removes values and disables rows |
| Runner profiles | `native-run-profiles`, exact workspace key | Include; validate referenced requests, collections and environments |
| Recovery drafts and desktop tabs | `native-draft/{workspace}`, `native-desktop`, exact workspace key | Optional; preserve revision relationships; never treat unsaved edits as saved requests |
| HTTP history and runner summaries | `native-history/{workspace}`, `native-runner-reports`, exact workspace key | Optional; inert saved data only |
| GUI preferences and Local Services definitions | `native-gui-session`, exact workspace key | Host-validated extension; application must not depend on GPUI or accept an unchecked opaque blob |

Installation activation, migration journals/source backups, other workspaces,
in-memory credentials, cookies, live connections, running services, active jobs,
retained response traffic and external file/certificate contents are excluded.
History may retain user-provided inputs under its existing policy; its optional
inclusion must be visible, not implied to be sanitized diagnostics.

## Archive policy

Use the existing Serde JSON and SHA-256 dependencies. A logical archive is not a
new database engine, compression format or encrypted vault. Version and inventory
are explicit. Unknown versions, record kinds, duplicate keys, invalid references,
size violations and incomplete data fail before any destination activation.
Checksums detect accidental corruption; they are not signatures or authentication.

Portable mode reuses existing typed-secret exclusion and environment-value
redaction. Fuller backup requires explicit plaintext acknowledgement. Neither mode
scans arbitrary URLs, payloads, scripts, custom headers or configuration strings
for secrets. External paths must not be opened during inspection or restore.
Host extensions require their own bounded version/reference validation and policy.

The current storage capture limit is 4,096 live records, 4 MiB per value and 8 MiB
total UTF-8 namespace/key/value bytes. At most 64 nonempty selectors are accepted.
The framed transport and archive independently cap encoded JSON at 16 MiB; escaping can
exceed that limit even when raw content fits. Oversized results fail completely;
no continuation cursor or truncated successful archive is returned. Serde stops
record-array decoding at the record/raw-byte limits and serialization stops at the
encoded limit instead of allocating an oversized final archive first.

## Current application API

`WorkspaceCapture::capture` performs exactly one owner snapshot. Existing catalog,
request, desktop, history and Runner validators then read an immutable repository
view over those captured records. There are no subsequent live repository reads.
Every retained record must be visited by a supported validator; unreachable
collection/member/location rows fail rather than being silently ignored. Selected
environments, profile membership and desktop recovery references are checked.
Stale recovery base revisions remain intact; they are not silently rebased.

`encode_archive(ArchivePolicy::Portable)` excludes recovery/history/host records
even if the capture includes them. It reuses the existing request credential
exclusion and clears/disables environment values. `ArchivePolicy::Plaintext`
preserves the captured record values and revisions without normalization. GUI
callers must offer an explicit plaintext choice rather than silently selecting it.

`ArchiveInspection::parse` validates `rustman-workspace` version 1, a SHA-256 of
the canonical typed payload, inventory and supported repository schemas. A
portable label with non-redacted typed fields is rejected even when its checksum
has been recomputed. Inspection returns safe counts and validated private data,
not permission to write or activate a database.

The infrastructure `write_workspace_archive` adapter reuses the existing export
worker and same-directory temporary-file path. Serialization is off the caller's
executor; admission is bounded to four active export workers and does not queue
additional backup payloads. Publication uses a same-directory hard link with
create-new semantics, so a raced-in destination cannot be overwritten. Filesystems
without hard-link support fail closed. Unix files use mode 0600 and the containing
directory is synced after publication. A late sync failure or canceled caller can
have an uncertain outcome; inspect the destination before retrying.

`HostStateValidator` is an application port. Opted-in GUI/legacy host records are
rejected unless a host validator is provided. `HostStateContext` exposes only
workspace identity and effective request definitions from the same immutable
capture. It resolves selected desktop recovery drafts before saved requests;
unselected orphan drafts cannot satisfy a GUI reference.

The GUI adapter validates wrapper version 1 / session version 12 using exact
Serde round trips, without calling the migrating session loader. Unknown fields,
missing/defaulted fields, unsupported versions, foreign workspace identities,
noncanonical/duplicate/dangling/wrong-protocol request references, invalid service
profile/point identities and destructive startup normalization fail closed.
This is not a compatibility importer: an unsupported retained desktop host blob
is rejected even if a newer native GUI session exists alongside it.

GUI preferences and network/industrial Local Services definitions remain inert.
Incomplete addresses, seeds, payloads and numeric strings are preserved rather
than requiring a runnable configuration. External paths are never opened by host
validation. Start/Connect remains the separate runtime validation boundary.

The Settings workflow uses existing gpui-component Buttons, Checkboxes, Labels and bounded
Dialogs plus GPUI's native file/directory pickers. Export defaults to portable;
the alternative explicitly includes saved plaintext credentials and recovery.
History/Runner summaries and GUI preferences/Local Services are separate opt-ins,
reset to off when opening the export dialog. Portable export always excludes both.
When including GUI state, the UI atomically admits a session-save command before
export. The controller requires that exact generation to have been acknowledged;
a missing, failed or superseded save cannot silently export old GUI state.
Inspection
pins one validated archive until confirmed/discarded, not a mutable source path.
Restore consumes the preview once, including on failure. Corrupt/unsupported or
oversized files produce an error without creating a target. The result dialog
offers the verified inactive directory, not an unimplemented activation action.

## Restore safety

Restore requires a newly created isolated destination owned by a separate storage
process. The active database is not the restore target. Validate archive schema,
inventory and all supported typed data before writing; validate the resulting
destination after writing and reopening before offering activation.

Record revisions and draft base revisions must remain coherent. Copying values
through ordinary create operations and resetting every revision to one is not a
correct recovery restore. Do not silently drop invalid recovery references.
Failure or lost acknowledgement leaves the destination inactive; no automatic
write retry. Activation is a separate explicit step, not an import side effect.

`restore_workspace` accepts an inspected archive and a `RestoreTargetFactory`.
The Turso adapter creates a private `restore-{reservation}` directory and a new
owner. Wire protocol 5 imports exact live values/revisions in one immediate
transaction, only for an empty create-new owner (including no old tombstones or
documents). Ordinary and reopened owners reject this command.

The application reopens and revalidates every imported value/revision, generates
a new installation root inside the isolated target, and reopens/verifies again.
Only then is the owner closed and the pending marker removed. The receipt names a
ready but inactive destination. No source installation pointer is modified.
Normal adapter opens reject any pending marker. Canceling may leave a pending
directory; it must not be automatically opened, retried, or removed as unrelated
data. Owned cleanup verifies the reservation marker and rejects symlinked targets
and markers. A late finalization/sync failure may leave a verified ready directory
without a receipt; inspect it before retrying.

Write exports through a bounded create-new temporary file in the chosen target
directory, flush it, and publish only a complete archive. Do not overwrite an
existing file without the native confirmation flow. Cleanup must be limited to
files/directories owned by that specific operation.
