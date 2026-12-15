# Reusable Finite Workflows

Profiles store a typed ID, name, collection, ordered selected request IDs, optional
environment ID, run options and per-request rules. Up to 64 profiles / 2 MiB live
in a workspace-scoped optimistic record. Save/Delete require the displayed archive
revision; conflicts require an explicit reload. Requests are not copied into profiles.
Load and execution capture current saved requests and reject stale references;
opening a profile never executes traffic. Profiles can be moved through the dedicated workflow bundle described below;
ordinary collection exchange and full workspace backup remain distinct.

The GUI uses an official Select/Input/Button toolbar. Select then Load restores the
profile; Save updates the loaded profile, and Copy creates a new ID from the current
configuration. Reload discards unsaved runner configuration. Delete confirms and
removes only the selected profile. Request Rules opens official visual forms with an advanced JSON editor.
Expected values are saved user content, not secret-scanned; avoid storing credentials.

## Rules

Example for an HTTP or GraphQL step (use status 0 for successful unary gRPC):

```json
{
  "assertions": [
    {"kind": "status", "code": 200},
    {"kind": "exists", "pointer": "/data/id"},
    {"kind": "equals", "pointer": "/data/active", "value": true}
  ],
  "extractors": [{"pointer": "/data/id", "variable": "item_id"}]
}
```

JSON Pointer uses serde_json's RFC 6901 implementation: `/items/0/id`, `~1` for `/`,
`~0` for `~`, and an empty pointer for the whole document. Existence includes JSON
null; equality is typed JSON equality. Extractors accept strings, numbers and
booleans, not null/objects/arrays. String contents remain text; other scalars use
JSON encoding. Later requests can use `{{item_id}}`. Existing request variables
have higher precedence than run-local environment values.

Checks add constraints; they never turn a failed transport, script or GraphQL
operation into success. HTTP checks inspect the post-script response. All checks
must pass before any extracted value is published. Failed extraction publishes
nothing and follows the existing stop/continue policy. Values survive subsequent
steps and iterations in that run only, and a new run starts from saved inputs.
When no environment was selected, extraction creates an in-memory environment only.
No run writes extracted or script-mutated values back to workspace environments.

Limits: sixteen assertions and sixteen extractors per request; 512-byte pointers,
128-character ASCII variable identifiers, 64 KiB serialized rules per request,
512 KiB per plan, 1 MiB JSON inspection, 16 KiB per extracted value and 128 retained
extracted keys / 64 KiB per run. Existing environment and transport bounds apply.
Missing pointers, invalid JSON, type mismatches and limits are explicit failures.
There are no retries, custom query language, subscriptions or streaming workflows.

Reports contain only fixed rule kinds, zero-based indices and outcomes, alongside
existing protocol/status/assertion counts. GUI labels use one-based rule indices.
Reports never contain pointers, expected/actual values or extracted data. Summary
retention/export stays bounded to 2 MiB; oversized results remain visible in memory
with the existing persistence warning rather than silently losing the execution.

## Headless Runner

`rustman-runner` is a separate binary with no GPUI dependency. The desktop and CLI
use `rustman-runner-host` for the same HTTP cookie transport, dynamic values and
mixed executor assembly. Policy stays in application; `rustman-infrastructure`
owns the shared atomic export writer. CLI scripts use the same isolated worker
protocol, with the CLI executable as worker host.

Supply the active native database, workspace ID and trusted storage executable
explicitly. No current-directory discovery, legacy migration or new workspace is
performed. Close other owners of the database before using the CLI. This is not
simultaneous multi-process editing of a running GUI workspace.

```sh
rustman-runner --database /path/to/native.db --workspace WORKSPACE_UUID \
  --storage-worker /path/to/rustman-storaged profiles
rustman-runner --database /path/to/native.db --workspace WORKSPACE_UUID \
  --storage-worker /path/to/rustman-storaged run --profile PROFILE_UUID \
  --report /another/directory/report.json
```

`profiles` lists bounded identity/name metadata without traffic. `run` loads the
current saved configuration, applies the same rules/security/scripts, stores the
bounded summary and writes JSON to stdout. `--report` additionally writes an
owner-only atomic file. Output must be outside the database directory and cannot
replace the selected storage executable or CLI executable. Exporting to an existing
report replaces that file; review the destination first.

Session API keys can be supplied with `run --secrets-stdin` and a closed stdin
stream containing this object. Do not put secret values on command lines:

```json
{"credentials":[{"id":"SAVED_CREDENTIAL_UUID","value":"SESSION_VALUE"}]}
```

IDs must match API key configurations in the selected plan. Input is capped at
256 KiB, 128 unique credentials and 16 KiB per value, with a 30-second input timeout.
Values are held in the existing session-only credential store and cleared after
execution. No GUI credential session is inherited. Browser OAuth login/token
acquisition is not added to the CLI; unavailable OAuth credentials fail closed.
Existing saved Basic/Bearer fields are still user-managed saved content.

Exit codes: 0 completed, 1 execution/rule failure, 2 usage/configuration/startup
failure, 3 canceled, 4 output/report persistence failure. Ctrl-C cancels the active
step or delay; cancellation before execution has no report. Reports do not contain
actual/expected values or session secrets. If persistence/export fails after a run,
stdout remains the recovery copy when output succeeded.

The macOS package includes the CLI next to the storage worker in Resources. The
release gate includes independent headless process tests with real storage,
HTTP/GraphQL/gRPC, JavaScript, session authentication, Ctrl-C, stale references,
private report files and normalized GUI-service/CLI result equivalence.

## Portable Workflow Bundles

`rustman-workflow`, version 2, is a separate bounded envelope over native collection
exchange, not a database backup. The application can export 1-64 selected saved
profiles; the GUI Bundle action exports the loaded clean profile. Only referenced
saved requests, required collection ancestors and selected environments are included.
Version 1 remains accepted for basic fixtures only; custom fixture configuration
requires version 2. HTTP routes, GraphQL defaults and gRPC response settings reuse
Local Services validation and execution. TLS files and saved fixture authorization
are rejected before listeners start. Fixture response text is explicit exported
content, not removed by request credential exclusion; inspection lists only fixture
protocol, variable and whether it is configured.
Ordered steps, options and typed rules use local array references. New workspace,
collection, request, environment, entry and profile identities are assigned on import.

Collections > Import workflow bundle as copies opens the standard picker and an
explicit preview. The preview lists counts, renamed conflicts and known missing
external inputs. A single existing RecordStore transaction commits the collection
mutations and profile archive with optimistic revisions. Cancel/validation/conflict
leave no partial imported profiles or requests; importing never executes traffic.
Open editors and selected environment remain unchanged. Reopen/reload Runner to
select imported profiles.

Default export excludes typed credentials, common credential headers, and request
variable/environment values. Explicit Include exports available saved values, but
not runtime session secrets, certificates, proxy settings or file contents. The
bundle records excluded authentication references even when native exchange removes
the original authentication configuration. gRPC descriptor bytes travel with the
saved request. Unsupported/streaming workflow steps are rejected during import.

This is not a secret scanner: URLs, arbitrary headers, scripts, payloads, expected
assertion values, names and file paths remain user content. Review before sharing.
Requirement inspection detects declared session authentication, unavailable TLS,
workspace proxy, local body files and excluded values. It does not execute scripts
or prove every runtime template resolvable; ordinary execution validation still applies.

### Isolated CLI

```sh
rustman-runner inspect-bundle --input workflow.json
rustman-runner --storage-worker /absolute/path/rustman-storaged \
  run-bundle --input workflow.json --profile 1 --report /absolute/path/report.json
```

Profile numbers are one-based in inspection order. Bundle commands reject database
and workspace arguments; inspect needs neither worker nor network. Run creates a
private tempfile directory, imports atomically into a real Turso worker, and uses
the same capture/executor/report path as native profiles. The owner is closed and
the temporary directory removed on normal completion and controlled failure/cancel.
Abrupt process termination can leave an OS temporary directory; this is not a
crash-proof secure erasure guarantee.

Run-bundle accepts explicitly named variables and API keys through `--inputs-stdin`
for the selected profile. It fails closed for other external requirements; import
into the GUI and configure those inputs instead. UUID-based `--secrets-stdin` is
limited to native-database runs. Portable execution ignores
ambient proxy configuration and denies artifact reads at the executor boundary,
including files introduced by pre-request scripts. Only explicit execution sends
traffic. Saved reports in the disposable workspace disappear on cleanup; stdout and
an explicit report export are the durable outputs. Report export cannot overwrite
the input bundle, executable or temporary database directory. Existing exit codes
0/1/2/3/4 retain success/failure/input/cancel/output-failure meanings.

Limits reuse the 2 MiB exchange envelope, 1024 record mutations, 4 MiB transaction,
64 saved profiles and existing finite-run/rule budgets. The CLI reuses the already
locked Rust tempfile library rather than custom temporary-directory cleanup.

## Visual Rule Authoring and Diagnostics

Rules opens official gpui-component Select/Input/Form rows for Status, Exists,
Equals and Extract. Expected JSON retains its type; extraction uses RFC 6901 and
bounded identifier validation. Visual/JSON switches validate before conversion and
never silently drop invalid edits. JSON remains an advanced mode, not a second
rule engine. Row subscriptions are owned and released with rows. Rule buttons show
counts, and the profile Save asterisk indicates local unsaved configuration.

Script protocol v3 adds a readiness marker. The existing total two-second worker
budget covers startup, input delivery and execution. Bounded reads, null stderr and
explicit child reaping prevent unbounded output or blocked stderr; safe diagnostics
identify stages/faults without echoing worker content. No automatic retry or longer
worker deadline was added. Completion preserves post-script failure diagnostics.
Independent stdout, persistent-summary and file-export attempts preserve other
outputs when one output fails.

## Explicit runtime inputs

Preflight and `inspect-bundle` report typed, per-profile input requirements with
step and field locations. HTTP/GraphQL status rules accept 100-599; gRPC accepts
0-16 in both visual and JSON editors. Template analysis follows enabled request
and environment scopes and earlier extractors. Arbitrary JavaScript is not
statically evaluated; script-dependent inputs are marked optional/deferred.

The runner requests missing inputs using masked native `gpui-component` inputs.
Canceling this dialog sends nothing. CLI `run` and `run-bundle` accept
`--inputs-stdin` with UTF-8 JSON (never command-line values):

```json
{
  "variables": [{"name": "BASE_URL", "value": "http://127.0.0.1:8080"}],
  "api_keys": [{"name": "step_1_api_key", "value": "session-only-value"}]
}
```

Variable names are unresolved template names. API key aliases identify the first
ordered step using that credential, independent of local UUIDs. Inspect again
after changing request order or authentication. Values are bounded to 16 KiB each,
64 KiB combined, 128 entries, and 256 KiB JSON; stdin closes within 30 seconds.
Unknown, duplicate, empty or missing required bindings fail before network work.
All bindings validate on a private plan/session before injection. The interactive
API key session, persisted requests/environments/profiles and reports are unchanged.
These are not vault entries; native input widgets are not a secure-memory vault.

Portable execution still rejects implicit file/certificate/proxy configuration
and unsupported authentication acquisition. Only the selected profile's runtime
requirements block execution; import and inspection never start services.

## Managed workflow fixtures

`Fixtures (N)` in the runner configures up to one HTTP, GraphQL and gRPC basic
service. Profiles and portable bundles retain only protocol and endpoint variable:

```json
"fixtures": [
  {"kind": "http", "variable": "HTTP_URL"},
  {"kind": "graphql", "variable": "GRAPHQL_URL"},
  {"kind": "grpc", "variable": "GRPC_URL"}
]
```

Use `{{HTTP_URL}}/health`, `{{GRAPHQL_URL}}`, and `{{GRPC_URL}}` in saved inputs.
gRPC still requires embedded descriptors and an explicitly selected unary method;
fixtures do not perform reflection or mutate the saved request. The existing
`rustman.inspection.Inspection/Echo` service accepts a `text` field.

Inspection/import/save never start listeners. Explicit Run starts private,
127.0.0.1:0 basic simulators after rule, binding and fixture validation. Fixture
names cannot shadow saved variables, dynamic names or extractor destinations.
Startup failure cleans previously started fixtures. Completion/failure/cancel
await owned-service cleanup before reporting; task drop schedules owned cleanup.
The concrete private manager also cancels its servers when its owner is dropped.
No global Local Services shutdown is issued. Abrupt process termination is not
an async-cleanup guarantee; the OS owns final socket reclamation.

This phase intentionally excludes custom routes, TLS, fixed/external bind
addresses, OAuth servers, industrial fixtures and startup scripts. Configure
those separately in Local Services; portable workflows never read such local
files implicitly. Binding values and allocated ports are never saved to profiles,
environments or safe runner reports.
