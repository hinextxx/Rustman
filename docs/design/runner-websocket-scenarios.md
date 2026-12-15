# Bounded WebSocket workflow scenarios

## Scope and contract

The sequential Runner handles WebSocket steps independently of interactive sessions.
A saved WebSocket request is eligible when its endpoint is nonempty,
its outbound payload is text or binary, and it has no scripts. Its workflow
rules must contain exactly one `websocket_echo` assertion. This explicit opt-in
sends the resolved saved frame and waits for a frame with identical type and
bytes. JSON Pointer rules can inspect a matching UTF-8 JSON payload afterward.
HTTP/gRPC status assertions are invalid for this protocol.

The scenario uses the existing preparation, authentication, TLS/proxy and
WebSocket adapter ports. Each step opens an isolated runtime. It never borrows
an interactive connection, subscribes indefinitely, reconnects or retries.
Connect/send/receive share the Runner step deadline. Admission is capped at
1 MiB per outbound/inbound frame, 1 MiB cumulative received payload and 256
events. Unmatched frames count toward both budgets; remote close and exhaustion
fail with fixed, non-secret diagnostics. Frame bodies never enter reports.

This is an inspection/admission budget, not a whole-process RSS guarantee. The
existing runtime has a bounded 64-event adapter relay; the scenario host uses
one session, one queued command and eight subscriber events. Backpressure and
the per-frame cap bound queued payloads, but those queues can retain more than
the 1 MiB cumulative inspection limit before the consumer stops them.

## Cancellation and terminal results

The Runner may drop an execute future on timeout or Stop. The executor therefore
retains the step's command port independently of that future. A completion hook
awaits runtime shutdown after every outcome, before publishing the row or
starting another step. Cleanup failure stops the run, keeps partial rows and
reports a fixed failure instead of claiming clean completion. Cleanup has its
own bounded grace period; it does not retry the request.

The existing local WebSocket simulator is available as an optional loopback,
automatic-port workflow fixture. Configuration reuses Local Services types and
validation. Rules, fixtures, datasets and JSON/JUnit reporting share desktop and
CLI paths. No credentials, runtime dataset values or live session IDs are saved
in profiles or exported reports.
