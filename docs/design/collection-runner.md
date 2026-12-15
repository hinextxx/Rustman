# Collection Runner

## Boundaries

The application captures a RunPlan from authoritative saved definitions in a
collection and its descendants. Drafts, editor selection and request runtimes do
not participate. The GUI sends typed IDs/options and renders metadata updates;
it does not execute HTTP, scripts, storage or file I/O.

The sequential engine receives a protocol-neutral RunnerExecutor port.
MixedRunnerExecutor dispatches HTTP, GraphQL query/mutation and unary gRPC.
HttpRunnerExecutor composes
the existing HTTP use case, script executor, artifact reader and transport ports.
The desktop composition root supplies Rustman HTTP transport, a fresh cookie jar,
script worker, workspace proxy preparation and dynamic variable generation. No
parallel HTTP implementation, dependency, retry loop or synthetic response is added.

Script environment updates flow to subsequent steps and iterations in the captured
run environment only. A run never writes those values back to the workspace. With
no environment selected, no persistent environment is created implicitly. Cookies
are shared within one run, not with manual REST sends or later runs. Request-level
policies still apply, including per-request proxy opt-in and HTTP timeout.

## Limits and Outcomes

- A catalog contains at most 100 saved requests, including unsupported protocols.
- Select 1-100 supported requests in explicit order; 1-100 iterations; at most 1000 steps.
- Inter-step delay: 0-60000 ms, including iteration boundaries.
- Whole-step timeout: 100-300000 ms, covering preparation, artifacts and scripts as
  well as transport. An existing shorter request timeout can expire first.
- Captured serialized request definitions total at most 8 MiB. Existing environment,
  script, response and artifact limits still apply; this is not a process-memory cap.
- HTTP 200-399 with no failed assertions passes. HTTP failures, preparation/script
  failures, timeouts, cancellations and skipped steps are distinct result states.
- Stop-on-failure skips all remaining steps; continue-on-failure keeps a failed
  overall status while attempting the rest. No step is automatically retried.

One desktop run is active at a time. Each run has an execution ID, cancellation
token and latest-value watch channel. Progress does not accumulate unbounded events.
Stop uses the command-control path independently of ordinary command admission.
It cancels an active step or inter-step delay. Dropping the controller/GUI admission
also cancels owned work. Late completions are checked against the active execution ID.
Cancellation is cooperative with the existing execution ports; it is not a hard
real-time guarantee for arbitrary custom executors.

## Native Workflow

Collections > collection menu > Run collection opens a dedicated REST Runner tab.
The native controls provide environment choice, settings, request checkboxes,
reordering, Run/Stop and a scrollable results table. Unsupported protocols, GraphQL subscriptions and gRPC streams remain visible
but unselectable, with explicit reasons. Results can be filtered and selected for bounded summary details.
Running does not change the selected REST editor or its last manual response.

Results populate on termination; progress shows the active request and step count.
Configuration can be saved as a run profile; see reusable-workflows.md. Profiles
are finite user-invoked configurations, not scheduled jobs.
Opening a historical summary does not reconstruct or rerun an old request plan.
When there is no current catalog, Run stays disabled until a collection is chosen.

## Reports and Export

Terminal summaries use the existing RecordStore/Turso worker. A workspace-scoped,
versioned archive retains at most 10 summaries and 2 MiB serialized JSON, pruning
oldest summaries first. Each update is a compare-and-swap transaction. Invalid or
corrupt records are rejected without replacement. Saving the identical execution
again is idempotent; changing a retained execution is a conflict.

A summary contains identities, user-defined names, options, timing, terminal status,
HTTP status and assertion counts. It excludes URLs, headers, credentials, payloads,
scripts, console output and assertion text. User-defined names are not secret-
scanned; review exported names before sharing. A failed save keeps the result and
its in-memory export available, with a persistence warning after completion.

Recent runs are accessible both from Runner and the Collections file menu. Loading
records never invokes an execution port. Restart does not resume unfinished work.
JSON export has format rustman-run-report, version 1 and a 2 MiB ceiling, using the
shared owner-only, same-directory atomic file writer. Reports are not imported as
requests and are not included in native collection exchange or a workspace backup.

## Non-goals

No concurrent load generation, streaming workflow execution, schedules,
response-body archive, report importer, or cloud sync. The separate headless Runner
uses the same finite execution services; see reusable-workflows.md.

## Finite GraphQL and gRPC Steps

GraphQL uses the existing HTTP execution port without HTTP scripts, with resolved
JSON variables, manual headers/auth and shared session/TLS/proxy preparation.
Redirects are disabled. HTTP 2xx plus a valid data envelope without nonempty errors
passes; HTTP 200 with GraphQL errors fails. The existing async-graphql parser checks
operation selection and rejects subscriptions before transport. Query documents
are capped at 256 KiB and the final JSON payload at 1 MiB. Response retention uses
the existing 16 MiB transport bound, and report records never retain payloads.

Unary gRPC requires saved descriptors and a selected non-streaming method, checked
both at plan capture and execution. GrpcService supplies schema inspection and
execution; no tonic/protobuf dependency enters application code. Shared TLS/mTLS
and session authorization are prepared per step; proxies/query API keys fail
closed. OK plus exactly one message passes. Status 4 is a timeout. Cancellation
and outer step deadlines drop owned calls and take priority over ordinary commands.

Each result carries a protocol and either HTTP or gRPC status, not fabricated
HTTP codes for RPC failures. Existing HTTP script environment updates remain
run-local and are visible to later protocol steps. Stored reports retain the
same 10-report / 2 MiB budgets and do not contain bodies, metadata or credentials.
