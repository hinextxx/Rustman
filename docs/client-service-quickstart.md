# Client and Service Productivity Quickstart

Rustman clients and services are independent tools for external peers. An internal
loopback session is useful during development but is not device qualification.
None of these workflows requires Runner; it remains maintenance-only for this phase.

## Find, Author and Save

1. Use the titlebar Quick Open button or Cmd/Ctrl+P. Search saved request names,
   protocols, collection names or network service configuration names. Enter opens
   the selected result without sending, connecting or starting a service. Escape
   closes the dialog. The list shows at most 100 matches; refine the query.
2. REST and GraphQL endpoint fields have a variable-name insertion action. The
   list shows origin and unresolved names, not values. Request variables take
   precedence over environment variables. Inspection runs no script and is not a
   final wire-request preview. Change the environment and reopen to refresh names.
3. Use the request's explicit Save. It saves that definition, not unrelated dirty
   requests. Save All is separate. A failed save leaves a dirty draft and error;
   resolve the cause before retrying. Recovery drafts are not exported as saved
   requests. Restart does not reconnect clients or start services automatically.

## Debug an External NATS or Redis Peer

These experimental Realtime workspaces connect to an explicitly configured
external peer. Rustman does not provision a NATS broker or Redis service. Use a
trusted literal-IP endpoint; DNS is not admitted by these adapters.

For **NATS**, explicitly Connect before Core Publish, Request or subscription.
Text/JSON/Hex authoring preserves the selected bytes; ordered headers and the reply
subject are separate fields. Core publication is not subscriber-processing or
storage confirmation. Security supports qualified TLS/mTLS profiles and
session-only token, user/password or NKey credentials; saved definitions retain
references, not those secrets. Imported references require fresh local authority.

For **JetStream**, supply an existing stream and explicit-ACK pull consumer.
**Publish with ACK** reports the broker's stream/sequence and duplicate status.
**Fetch** retrieves a bounded set; inspect the selected receipt, then use
**ACK selected** deliberately. Clear only clears local inspection; it never ACKs.
Stale receipts cannot authorize a new session. A missing confirmation is uncertain,
not permission to republish. No stream/consumer creation or background pull runs.
See [NATS scope and limits](design/nats-core-workspace.md).

For **Redis**, enter `redis://IP:port/db` with database 0-15. Reads use explicit
Connect and Execute; SCAN's **Next page** follows only the matching retained
cursor. PubSub owns an independent subscription, and publication is explicit;
Redis PubSub is not database-isolated. Binary inspection/export retains exact
received bytes. Cluster routing is unavailable.

For TLS, enter `rediss://IP:port/db`, select a matching TLS profile with the
server's CA, then choose anonymous access or enter a session-only ACL username
and password in **Security**. The profile can include a client certificate.
Use plaintext only for anonymous operations on a trusted network.
See the [Redis connection guide](design/redis-debugging.md).

In **Writes**, author one key/value and condition, then **Review SET**. The bounded
dialog freezes resolved bytes and expiry policy; confirm only that reviewed
operation. NX is the create-only default. A review expires after two minutes.
Cancel before confirmation sends nothing; cancellation after possible admission
can leave an applied write and reports **Unconfirmed**, never rollback or retry.
The submitted scope remains attached to that outcome after draft edits.
Save/reopen restores inactive authoring only, never a result, connection or write
authority. See [Redis limits](design/redis-debugging.md).

## Document Requests and Collections

Open **Notes...** from a collection/request action menu, or a REST/GraphQL/realtime
request menu. The Kit source editor accepts optional Markdown documentation for
purpose, expected behavior and manual setup. Apply/Save validates a 16 KiB UTF-8
limit. Notes are documentation only: they never enter request headers, bodies,
scripts or protocol operations. Images, HTML and links are not rendered or fetched.

For a request, **Apply to draft** saves recovery input and marks the request dirty;
the request's ordinary **Save** commits the saved definition. For a collection,
**Save notes** commits only that collection's documentation. Unapplied text requires
an explicit discard confirmation before closing. After a storage error, input stays
available to copy; close and reopen to reconcile rather than blindly retry.

Native duplication, movement, collection exchange and workspace archives preserve
notes. Sharing notices apply: arbitrary secrets in notes are not automatically
redacted, even when known credential fields are excluded.

## Export a Saved Subset

Saved request and collection menus offer **Move to...** with a searchable
destination picker. Moving a collection preserves its children and identities;
moving a request does not save its dirty editor. Cancel changes nothing. A move
that would break a saved collection run profile is rejected; update that profile
first. Unsaved requests must be saved before they appear in this catalog action.

Open native collection export, choose saved collections/requests and explicitly
opt into any environments. Necessary parent collections are retained; unrelated
siblings are not. Review the frozen selection and credential policy before choosing
a file. Later edits cannot change that preview. Cancel writes nothing.

Exports have a 2 MiB JSON and 1024-record atomic import budget. Oversized exports
fail rather than silently splitting. Credential exclusion is not a secret scanner:
arbitrary bodies, paths and headers may still contain sensitive data.

## Browse OpenAPI Before Import

Open an OpenAPI source in the external import dialog, then **Browse operations**.
The offline explorer accepts bounded OpenAPI 3.0 documents: up to 2048 direct
operations, 256 selected per review, and 100 visible search matches. Search by
method, path or summary. Filtering retains selection; Select shown adds only the
visible matches. Edit source or Reload clears the previous catalog and selection.

**Inspect** shows a read-only generated template with parameters, headers, variables
and supported body examples, plus conversion diagnostics. The preview is limited
to 8 KiB and may contain sensitive example values. It is not a wire capture or a
schema validator. **Review selection** reuses the normal strict import gate and
then **Import atomically** creates only inactive saved definitions. An operation's
path parameters, effective servers, inherited security and components are retained
for qualification. Unsupported selected semantics still block; external and chained
references are not fetched. Referenced path items are disclosed but not resolved.

Back to selection preserves choices after a conflict/conversion failure. Import
acknowledgement uncertainty still requires workspace reconciliation, not retry.
No requests, scripts or services run during browse, inspection or import.

## Compare Two Responses

In a REST or GraphQL response body, choose **Compare**, then **Capture current
response**. After another response, choose **Compare to baseline**. Capture is
explicit, in-memory and scoped to the workspace session; new responses never
replace it automatically. Clear baseline drops it.

Status, retained header order and exact retained body text are compared separately.
Empty HTTP responses are supported. Truncated/image responses and bodies above
64 KiB or 2000 lines cannot be captured. Headers have a 16 KiB limit. This is not
semantic JSON comparison or a secret-free report; bounded diff computation may
approximate edit grouping. The result is a read-only Kit text view.

## Inspect Device Values Without Extra Traffic

Edit definitions directly in industrial tables. Commit/cancel remains explicit;
changing focus does not write to a device. Enum cells use selection controls.
Typed client writes require the existing preview/confirmation. In explicit Raw
mode, Enter sends the supplied raw value once. Neither path auto-retries.

Click a point's status for retained target, type, raw/decoded value, receipt time,
staleness and last write feedback. Missing evidence stays unavailable. A protocol
acknowledgment does not prove physical actuation, and raw adapter values are not
raw network frames.

Select Trend on up to four points/nodes in the current scope. Each has an independent
128-sample, session-only chart and scale. The horizontal axis is sample order, not
synchronized or proportional elapsed time. Trends reuse incoming observations;
they do not initiate polling. Click Trend again to remove a series; Close clears all.

## Operate a Service Independently

Configure Network Services or Industrial Services, then explicitly Start. Use the
actual listening endpoint, not a configured zero port. There is no service-to-client
configuration transfer action. Copy endpoint is an ordinary explicit workflow.

HTTP presets append editable routes; they do not execute clients. Route diagnostics
distinguish selection, exhaustion, prepared responses and canceled delays. Clear
logs and Reset scenario state are separate operations. While HTTP is running,
Inspect requests shows at most 64 session-only observations with explicit Refresh.
Body capture is off by default; enabling it retains only an 8192-byte prefix.
Clear/capture changes remove existing observations, without resetting route
sequences. Queries are omitted and most headers are masked; paths and captured
bodies may still contain secrets. Stop discards the inspector.

TCP/UDP Response action selects Echo, Fixed bytes or No response. TCP additionally
supports Close after first read. Actions apply after the configured delay; Stop
interrupts waiting. TCP reads are fragments, not messages, and closing does not
promise an on-wire RST. UDP keeps datagram boundaries. Stop before editing; Save
persists configuration only and never starts the service.

Industrial **Definitions** contain saved seed/configuration. **Live values** contain
observations and last-applied runtime values. Manual runtime updates do not rewrite
seeds. Start/Pause/Resume/Reset generation is protocol-capability-bound. Unknown
completion stays unknown; unavailable readback/notifications are not invented.

### Reviewed HAR request import

In Collections import actions, choose **HAR requests**, select a UTF-8 HAR 1.2
file, then **Browse entries**. Search and select only the requests you want;
**Inspect** reveals a bounded request-definition preview, including sensitive
headers, query strings and body values. **Review selection** must succeed before
**Import atomically** creates inactive saved requests. Cancel makes no change.

This is request-definition import, not traffic replay. Responses, browser state,
timings and scripts are not imported. Bodyless entries need `bodySize: 0`; text
and URL-encoded bodies need a known matching byte count. Multipart/files, encoded
or binary bodies, inconsistent query/body metadata and unknown request extensions
are blocked rather than silently changed. Existing names require explicit
**Import as copies**. No request runs until you open and explicitly send it.

### HTTP service route review

Stop HTTP before editing routes. **Duplicate** previews a disabled copy with the
same response, conditions and finite sequence; edit its matching rules before
enabling it. **Move up**, **Move down** and **Delete route** also show a review.
Cancel leaves the configuration unchanged. Confirmation applies to the current
workspace configuration and schedules its ordinary session save, not a listener
start. A changed configuration invalidates the review.

For candidates with the same path and method, the first eligible route wins and
an unconditional fallback must stay last. Different paths use Axum/matchit's
specificity rules: a literal such as `/users/me` takes precedence over
`/users/{id}`. `{name}` and a final `{*tail}` are matching syntax only, not response
substitution variables. Malformed/conflicting patterns and replacement of built-in
endpoints are rejected before Start. No custom matching or scripting language is
involved. Route switching preserves valid edits; validation failures keep the
current editor visible. The header editor shows enabled rows; inactive rows remain
retained when other fields are edited.
## Reusable Manual Service Events

For a running WebSocket, SSE or Socket.IO service, open **Send event**. The receiver
selector distinguishes all current peers from an explicit selection; **Refresh
peers** shows temporary receiver IDs, not delivery acknowledgements.

In **Event presets**, give the current message a distinct name and choose **Save
current as new**. Saved presets are independent workspace service data, not client
requests. Select a preset and click **Replace editor** twice to confirm replacement;
this never sends it. **Delete** likewise requires confirmation. Presets are private
plaintext included in workspace archives, limited to 16 per protocol, 64 KiB encoded
per entry and 256 KiB total. Large attachments may be valid for a one-off event but
too large for a preset. Storage failures preserve the editor; use **Reload** to
reconcile before saving again. No receiver IDs or endpoint configuration are saved.

To emit a short ordered sequence, enter a **Delay before step**, then **Append
current** for each message. Each step captures its message immediately; later editor
changes do not alter it. **Start N steps** captures the current recipient set and
queues each step once. Newly connected peers are excluded. **Stop sequence**, closing
the composer, or stopping/resetting the service cancels remaining steps. A step
already being queued may have a partial or unknown outcome; it is never retried.
Sequences are session-only, limited to 16 steps and 60 seconds of configured delay.
Progress reports queue admission, not delivery acknowledgement.

## Typed Network Service Responses

Stop a gRPC service before opening **Custom response**. Import `.proto` files with
their dependencies or a compiled **FileDescriptorSet** (256 KiB maximum). Select a
unary or server-streaming method and inspect **Output fields** for protobuf JSON
guidance. **Validate only** does not save or start; **Validate and apply** stores the
checked definition. For streams, supply a JSON array, interval and named terminal
status. Metadata is sent as initial headers and on non-OK terminal errors; arbitrary
successful trailers and custom client/bidirectional streams are not supported.

The GraphQL service has a fixed schema, not an arbitrary resolver engine. Configure
the default greeting, initial counter, nullable error text and finite tick prefix,
count and interval. `{ hello counter error }` demonstrates data and errors together.
Configuration import/reload never starts a listener; use explicit **Start**.

**Reset runtime** affects only supported mutable scenario state: HTTP sequence
positions, the GraphQL counter, issued OAuth fixture credentials, or CoAP resource
values. Its tooltip states the scope; other services disable this action. In
**Runtime**, **Clear observations** starts a new event-count window without changing
runtime values, traffic history or saved configuration. The reset itself contributes
one system observation. Neither action stops the listener or edits saved profiles.

## Independent Network Service Profiles

Stop the selected service before opening **Profiles**. The manager keeps named
definitions separate from the current editor's ordinary recovery state. Enter a
distinct name and choose **Save current as new**, or select a saved definition
and **Copy selected as new**. **Replace selected with current** retains that saved
identity while replacing its settings and name. Replace and delete require a
second click; a revision conflict requires **Reload saved list**, never an
automatic overwrite.

**Load selected into editor** requires confirmation and replaces that protocol's
settings, including HTTP routes, test credentials and network-exposure preference.
It does not save another named profile, start a listener, or change any client.
Review the loaded bind and exposure setting before explicit **Start**. Definitions
that the editor cannot represent completely are rejected without partial changes.

Limits are 16 names per protocol, 2 MiB encoded per definition and 3 MiB per
protocol. Saved profiles and workspace archives are private plaintext, not a
credential vault. TLS paths remain references; file contents are not embedded or
read when profiles are saved/loaded. Use test credentials, not production secrets.

## OPC UA Monitoring Scope

Group settings are requested values. The summary above monitoring controls shows
the selected group's current-session subscription ID and actual server publishing
interval; the table's detail columns show actual sampling and queue settings.
Unavailable values are not inferred from requests. Stop a group before changing
its timing, queue or deadband, then subscribe explicitly again.

Fresh-receipt counts do not imply Good quality. Inspect each node's status and
source/server/receipt timestamps. Samples are latest values, not lossless event
history. Disconnect, Stop or a new session invalidates acknowledgement scope;
saved definitions restart inactive and do not restore old remote handles.

### BACnet Indexed Properties and Lease Inspection

Browse & Monitor filters only loaded rows; filtering never scans the network.
Use Property List targets such as `device:389001/object-list[0]` for array length,
`device:389001/object-list[1]` for its first entry, and
`analog-value:1/priority-array[4]` for priority 4. The example device instance is
not an automatic discovery range. Null in a priority slot is an observed
relinquished value, unlike `--` with a property error.

In Read / Write Property, explicitly write Null to present-value at the same
priority to relinquish that command. Read again to inspect the effective value:
another priority may still control it. An acknowledgement is not physical actuation.

COV rows report process ID, requested finite lifetime and renewal outcome. A local
remaining-time estimate is shown only when renewal is disabled; managed expiry is
unknown, not inferred from when the GUI refreshes. Expired/interrupted samples are
stale. Unsubscribe on the row removes that exact lease; there is no automatic read
polling fallback. Reconnect starts with no subscriptions or retained live samples.

### DL/T 645 Scalar Identifiers

Identifiers selects a qualified scalar into the draft without reading it. Choose
Read current or Add to list explicitly. The read-only 2007 catalog includes:

- `00010000` / `00020000`: forward / reverse active energy, kWh.
- `02010100` / `02010200` / `02010300`: phase A / B / C voltage, V.
- `02800002`: frequency, Hz.

The pinned upstream dictionary supplies numeric scaling. Raw decoded data is
retained for inspection; unsupported identifiers, including signed current and
power, do not acquire inferred units. Wrong-length or invalid BCD responses close
the session and require explicit reconnect, never automatic retry. The independent
service can provide voltage/frequency through existing raw-byte points; it does
not yet offer engineering-value generation for those identifiers.

### Interrupted PLC Operations

FINS read/write exchanges close their session after interrupted or partial TCP
delivery, including cancellation. Reconnect explicitly. A timed-out write may
already have changed the PLC; read back deliberately before deciding whether to
send another command. Rustman does not replay the write. A correlated PLC end code
is instead a completed rejection and does not by itself require reconnect.

S7, EtherNet/IP, FINS and MC expose qualified subsets, not interchangeable address
spaces or atomic batch transactions. Existing internal services exercise basic
readback only; their success does not certify an external vendor PLC. S7 and
EtherNet/IP service implementation debt remains frozen.
