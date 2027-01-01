# Rustman capabilities

The table describes the available workflows and their limits. Experimental protocols require independent verification against the intended peer.

| Capability | Implementation and limitations |
| --- | --- |
| HTTP | Params, headers, Basic/Bearer and session-only API Key auth (header/query; redirects disabled), session-only OAuth 2.0 (Client Credentials, browser PKCE S256 and explicit refresh) with resource-origin scope and independent token TLS/proxy, bodies, scripts, cookies, timeout, cancel, redirects, proxy opt-in, scoped private-CA/mTLS profiles, history, import/export |
| Request table authoring | Ordered descriptions for REST params/headers/form/variables and GraphQL headers survive Save, recovery, duplication and native exchange without entering protocol input. Reviewed CSV/TSV Append/Replace and copy/file export preserve duplicate, empty, disabled and multiline cells; 2 MiB / 1024-row exchange limits. Exports are plaintext, not a secret vault or spreadsheet-formula sanitizer |
| Environment table authoring | Inline enabled/key/value editing, ordered rows, explicit optimistic Save/Discard, dirty dismissal and Quit guards; reviewed CSV/TSV Append/Replace, copy and atomic native file export. Unique nonempty trimmed keys remain required; text, multiline and disabled values survive restart. 1024 rows / 2 MiB; plaintext values |
| Variable context inspection | Frozen request/environment/dynamic source and precedence, effective/shadowed/disabled definitions, missing/recursive references and named REST/GraphQL/gRPC literal fields. Results exclude values; scripts, collection defaults, session security and file contents require separate execution validation. Bounded checks report incomplete inspection explicitly |
| GraphQL | Queries, mutations, schema, subscriptions, headers/auth; editable HTTP operation timeout 100-300000 ms; session API Key/OAuth and scoped private-CA/mTLS for HTTP and subscriptions; independent connection_init JSON; explicit proxy is HTTP-only |
| gRPC | Native HTTP/2 dynamic unary and all three streaming shapes, reflection or selected .proto import, grouped searchable methods, bounded input/output field inspection, explicit JSON templates, metadata/status/trailers, half-close/cancel/deadline, saved definitions and scoped TLS/mTLS/session auth; no proxy or gRPC-Web |
| WebSocket | Frames, subprotocols, headers/auth, priority disconnect, 32 desktop connections; session API Key/OAuth, scoped private-CA/mTLS, idle credential invalidation; no proxy or certificate-bypass support |
| SSE | Event filter, headers, None/Basic/Bearer and session API Key/OAuth, reconnect/stop; scoped private-CA/mTLS and explicit proxy; event-driven idle expiry/clear and checks before reconnect |
| Socket.IO | Namespace, path, events, acknowledgements, reconnect, disconnect; independent namespace JSON and session handshake authentication, private-CA/mTLS, terminal-failure classification; no proxy support |
| MQTT | Text/JSON/Hex publishing, bounded binary files, confirmed subscribe/unsubscribe with granted QoS, QoS 0 transmission versus QoS 1/2 broker ACK, ten-second confirmation deadline, transient subscription state and received QoS/Retain/DUP metadata; keepalive, credentials, will, scoped MQTTS/WSS private-CA/mTLS; uncertain operations require explicit reconnect; not broker administration |
| TCP / UDP | Native saved requests, variables, text/hex, cancellation and bounded traffic views; TCP supports scoped private-CA/mTLS, UDP remains raw datagrams. Neither provides application-delivery guarantees |
| Raw serial | Saved device/framing/payload definitions, exact Text/Hex bytes, bounded delimiter/fixed-length receive, explicit cancellation and read-only retained traffic; inactive restore, no automatic sends |
| CoAP | UDP GET/POST/PUT/DELETE, confirmable requests, explicit Content-Format/Accept and deadline, bounded blockwise exchange and Observe; saved Text/JSON/Hex authoring preserves exact bytes; bounded read-only response inspection and exact-byte export; no DTLS |
| NATS | Experimental Core explicit publish/request/subscriptions, exact Text/JSON/Hex bytes and ordered headers; scoped TLS/mTLS and session-only token/user-password/NKey authentication. Limited JetStream publishes with ACK and bounded fetch from existing explicit-ACK pull consumers, identity-bound ACK, redelivery metadata and inactive saved authoring. No broker provisioning, JWT/operator credentials, DNS, automatic reconnect/replay or delivery/durability guarantee |
| Redis | Experimental literal-IP client with TLS, optional client certificates and session ACL credentials, or anonymous plaintext. PING, TYPE, GET, STRLEN, TTL, bounded SCAN, exact or pattern PubSub, explicit publication and reviewed single-key SET with NX/XX and TTL. No automatic replay, DNS, cluster, command console, broad deletion, transactions or embedded service. [Connection guide](design/redis-debugging.md) |
| Collection Runner | Visual typed rules and portable saved profiles for sequential HTTP, GraphQL query/mutation, unary gRPC, bounded opt-in WebSocket echo and MQTT Publish/Round Trip; bounded JSON/CSV datasets, declarative assertions, run-local scalar extraction, whole-step timeout, Stop and partial JSON reports; no unbounded listeners, generic stream graphs or load generation |
| Authored Scenario Runner | Independent step IDs and inputs, finite Socket.IO/SSE/MQTT workflows, GraphQL/gRPC streams, CoAP, framed TCP/UDP/serial, qualified industrial reads and explicitly approved Modbus write/readback; bounded rules, cleanup, portable CLI execution and safe summaries. Common industrial inputs use typed native forms with an Advanced JSON escape hatch; native portable exchange and ten bounded recent summaries are available. OPC UA notifications are fresh snapshots, not lossless history |
| Headless Runner | Separate pure-Rust CLI; explicit database/workspace/profile or isolated portable bundles, shared GUI execution services, private runtime values/datasets via bounded stdin, Ctrl-C, JSON and optional JUnit reports with independent explicit destinations and exit codes; no GUI dependency, browser OAuth or automatic migration |
| Workspace settings | Persistent TLS certificate profiles and HTTP/HTTPS proxy slots; REST/GraphQL/SSE proxy opt-in and WebSocket certificate selection; environment/request variable substitution |
| Persistence | Native Turso records; saved revisions and recovery drafts; conflict checks and worker restart gates |
| Network services | Configurable HTTP/HTTPS routes and optional mTLS, fixed-schema GraphQL, WS, SSE, secure Socket.IO, experimental MQTT/MQTTS/WS/WSS, TCP, UDP, descriptor-based gRPC, CoAP and managed OAuth fixtures; loopback by default. Standalone GraphQL/WS/SSE fixtures do not inherit client TLS capabilities. MQTT delivery-QoS negotiation is not conformant in the pinned broker |
| Named network service profiles | Stable service-owned identities, stopped-service Save/copy/replace/delete/load, scoped revision checks and inert restart/archive validation; 16 definitions per protocol, 2 MiB each / 3 MiB total. Test credentials and file paths are private plaintext; referenced files are not embedded. Loading changes the editor only |
| Manual service events | WS/SSE/Socket.IO bounded receiver inventory, explicit targeted/broadcast queueing, saved payload presets and finite session-only sequences with Stop. Start captures recipients; late peers are excluded. Queue admission is not a delivery ACK; Socket.IO races can partially publish |
| Industrial | Ten client families with separate service workspaces. Modbus TCP and RTU share a family. SNMP uses its own agent and notification model. See the [protocol overview](../README.md#protocol-support). |
| Industrial client point lists | Empty protocol-scoped creation, point editing, independent filtered selection, enable/disable, inactive copies, confirmed deletion, JSON/CSV exchange and explicit Save; Apply/Discard/Cancel protects unapplied forms on list/protocol/transport navigation; acquisition stays explicit |
| Inline industrial point cells | Table-first definition editing, enum controls, explicit client writes and service runtime-value actions; optional advanced inspector with Discard and row menus; unfinished-cell navigation/Save/quit guards and pending-write ownership; no blur-triggered writes or hidden-form Send |
| Modbus read recovery | Session-only, default-off recovery of repeating TCP point reads; five bounded attempts, cancellation, retained stale values and receipt age. Device exceptions are isolated; invalid replies and worker failures stop. No automatic writes, one-shot reads or RTU recovery |
| Modbus read/write bounds | Same-unit contiguous point planning, exception split and per-point raw/decoded outcomes; adapter validates ranges and typed response lengths/ACK addresses using unchanged upstream public APIs. Invalid replies close uncertain sessions without retry; no atomic snapshot, implicit inverse scaling or actuation claim |
| Industrial acquired-value export | Frozen bounded All/Filtered/Selected CSV/JSON captures; values, raw data, status and original receipt/source times. Missing data stays missing; numeric strings preserve precision; no implicit network request or persistence of live samples |
| Industrial value simulation | Modbus TCP/RTU, OPC UA, IEC104, FINS, MC and BACnet share per-point rules and Start/Pause/Resume/Reset/manual controls, limited by type; DL/T 645 supports static/energy ramp. Saved seeds stay separate from runtime values. OPC UA uses native notifications/readback; IEC104 has spontaneous notifications but no local observed-value API. BACnet generated COV is unavailable. Unknown updates require restart; S7/EtherNet-IP remain static |
| OPC UA monitoring | Four read-only groups of 64 nodes with inactive create/copy and inline NodeId editing, identity-bound sample invalidation, confirmed group and filtered-node removal, independent selection, JSON/CSV exchange, explicit Save and true empty restore; session-only opt-in recovery of acknowledged definitions with five bounded attempts, Stop/Cancel and stale-sample feedback; no write replay, automatic trust, security fallback or historical gap recovery |
| DL/T 645 | Experimental 2007 read-only serial/transparent TCP client; explicit meter/identifier, bounded polling, raw data plus qualified energy, A/B/C voltage and frequency scalars; local multi-meter fixtures and saved profiles; no 1997, broadcast discovery, follow-up frames or writes |
| IEC104 | Experimental trusted-lab IPv4 telemetry/GI, loopback shared-runtime point simulation and separately enabled direct single/double/float controls; local station confirmation lacks termination, so completion is unverified; no SBO, TLS or automatic replay |
| SNMP | Experimental plaintext v2c/UDP: numeric GET/GETNEXT/GETBULK/bounded Walk and opt-in polling; independent read-only agent with inline seeds/manual runtime values; bounded Trap/Inform receiver and explicit one-shot sender. Exact uint64/bytes, unsaved communities, inactive restart and explicit lifecycle. No v3, SET, MIB names, automatic notifications or durable-delivery guarantee |
| Import / export | Reviewed cURL, Postman collection/environment and OpenAPI 3.0 request-template imports with retained source, explicit diagnostics, reject/copy naming policies and atomic inactive commits; unsupported security/request semantics block conversion. HTTP request code export; native collection exchange v1 with previews and atomic import |
| Workspace archives | Consistent portable/plaintext archives; optional GUI/service/history records; validated inactive restore with exact revisions; activation is a separate explicit workspace selection, not automatic import behavior; no encrypted vault |
| Workspace selection | Private create/open preview, explicit selection, acknowledged runtime/storage shutdown, verified own-bundle relaunch or truthful explicit reopen for unbundled executables, installation-level identity lease and missing-target recovery |
| HTTP session inspection | Metadata-only cookie inventory with explicit remove/confirmed clear; request context summarizes variable origins without sending or running scripts |
| Schema lifecycle | GraphQL/gRPC current, stale, failed and canceled states retain usable prior content without certifying it current; GraphQL caches one parsed document and virtualizes type rows |
| Retained results | Native response cache 64 MiB with 20 MiB per-response limit; GraphQL tab cache 32 MiB; recent traffic logs 2 MiB each with labeled long-field previews |
| Response inspection | REST read-only cached previews (32 KiB / 400 lines); literal case-sensitive full retained-text search with previous/next and at most 1000 match contexts; header/cookie filters; copy/export preserve full retained text, including CRLF and final newlines |

## IEC 104

| Capability | Admission |
| --- | --- |
| GI and SP/DP/scaled/float telemetry | Experimental trusted-lab IPv4; bounded values/events |
| Live values, quality and periodic station data | Loopback-only; definitions saved, live data not saved |
| Direct single/double/float controls | Explicit client permission plus target/value confirmation; each has independent golden-frame and local readback tests |
| Local control completion | Confirmation only; no fabricated termination; close uncertain session and require explicit reconnect/readback |
| SBO, timed commands, clock/reset/counter system operations | Not admitted; relevant station requests rejected |
| TLS, automatic replay/reconnect, raw frames, sequence wrap, physical station interoperability | Not qualified in this profile |

## Security and Persistence Limits

- Workspace proxies now have an editor under Settings. Blank explicit overrides
  disable them; request opt-in without a matching proxy fails rather than falling
  back to a direct connection.
- HTTP cookies remain in memory for the current application session.
- Workspace archives are plaintext, not encrypted or guaranteed secret-free. No
  cloud/team sync, credential vault or notarized distribution is claimed.
- Native collection exchange defaults to excluding typed credentials and variable
  values. Arbitrary user content is not secret-scanned. Files are limited to 2 MiB
  and imports to 1024 transactional records, not 1024 requests.
- Saved credential handling varies by field. Some values can be unavailable after
  restart; local saved settings are not a credential vault. Exports and inspected
  payloads may contain secrets. Do not equate diagnostic redaction with payload redaction.
- Literal Basic/Bearer, legacy network authorization and MQTT passwords are saved
  plaintext request/recovery data. Session Security/API Key/OAuth values remain in
  memory. Masking does not encrypt storage; see [field policy](design/credential-persistence.md).
