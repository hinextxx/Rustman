# Acquired Value Export

`Export values` is independent of the existing CSV/JSON definition buttons.
It is available on client point lists and OPC UA monitoring groups, including
while acquisition is active. Row selection and search never change acquisition.

## Capture Contract

- Clicking the button copies the current applied list/group and cached values.
  The confirmation dialog and file picker use that immutable capture, even if
  polling continues, another node changes, or the client disconnects meanwhile.
- All exports every definition in that list/group, including disabled rows.
  Filtered uses the search at capture time. Selected includes selected rows
  hidden by search. Counts are displayed before choosing a destination.
- Missing samples remain absent. Error/stale/disabled/snapshot status is the same
  policy used by the table. Failed point reads retain the last successful raw
  value, decoded value and receipt time together; they do not refresh that time.
- OPC UA source/server timestamps are included when supplied. Local receipt
  timestamps are not substituted for device timestamps. Monitoring captures
  are latest samples, not notification history or atomic device snapshots.
- No network read, subscription, write or workspace save is caused by export.
  Definition Save does not persist cached values, selections or live sessions.

## Format and Safety

JSON uses schema `rustman.acquired-values.v1`. Numeric values carry explicit
`unsigned`, `signed` or `float` types and string payloads to preserve 64-bit
integers across spreadsheet and JavaScript readers. Non-finite floats remain
explicit strings rather than becoming JSON null. Nested values preserve types.
CSV has the same metadata and stores typed values in `value_json` / `raw_json`.
Missing CSV values are empty, not zero. Formula-like text receives a leading
apostrophe; ordinary CSV quoting still follows the csv crate.

Captures support at most 128 rows, a cumulative 8 MiB value budget and 32 nested
levels. Serialization has a separate hard 8 MiB output bound and runs off the
UI thread. Existing infrastructure publishes owner-only files through a
same-directory temporary file and atomic replacement; encoding failure does
not truncate an existing destination. Files are plaintext and may contain
sensitive device data; the confirmation dialog warns before exporting.

The application layer owns capture types and scope policy. GUI child views own
cache-to-capture mapping, the common dialog owns user decisions, and the export
adapter reuses CSV/Serde and the infrastructure file publisher. No protocol
library changes or new dependencies are required.
