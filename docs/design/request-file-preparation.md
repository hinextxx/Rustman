# Request File Preparation

File bodies and multipart files are references, not imported attachments. Save,
collection exchange and workspace archives retain paths; they do not embed files.
Send and code generation use the existing asynchronous preparation boundary.

- Single files are limited to 32 MiB. Multipart is limited to 64 MiB total;
  each file read receives the smaller of the per-file and remaining body budgets.
- Invalid explicit multipart filenames fail before file I/O. Disabled rows are
  ignored. Missing files, directories and special files fail without transport.
- Metadata is checked before opening and on the opened handle. Reads are bounded
  even if the file grows. Size/modified-time changes on the handle reject the
  result; this is best-effort detection, not an atomic filesystem snapshot.
- The GUI Check file action inspects metadata on a background executor. It does
  not read/send bytes or certify future availability. Templates are checked by
  execution preparation rather than interpreted by GUI filesystem code.
- Picker and metadata completions require the original workspace, request,
  body kind, input path and operation generation. Request navigation, type
  changes, a newer operation or shutdown invalidates the old completion.
- The existing execution cancellation/attempt identity remains authoritative.
  No synchronous filesystem I/O occurs in render or in input callbacks.

Verification uses the production multipart process example and representative
isolated native clicks. Unit cases and third-party sources remain unchanged.
