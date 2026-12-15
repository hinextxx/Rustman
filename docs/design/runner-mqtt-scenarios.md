# Bounded MQTT workflow scenarios

MQTT joins the existing sequential Collection Runner through the same application
executor used by the desktop and headless CLI. A step must explicitly select one
`mqtt_publish` or `mqtt_round_trip` assertion. No implicit MQTT execution follows
from merely selecting a request. Other protocols reject these assertion types.

## Authoring and outcomes

- Publish sends the resolved saved topic/payload once. QoS 0 completion means
  transmitted, without broker acknowledgement. QoS 1/2 completion requires the
  matching upstream PUBACK/PUBCOMP. Neither proves delivery to another client.
- Round Trip subscribes to the exact resolved publish topic at the publish QoS,
  waits for successful SUBACK and command completion, then publishes once. It
  requires both publish completion and a non-retained incoming message with the
  same topic and exact bytes. Incoming QoS is not rewritten or treated as a
  delivery-QoS conformance assertion.
- JSON Pointer assertions and scalar extraction operate on matched UTF-8 JSON;
  they are rejected for Publish-only. Binary/empty payloads work without JSON
  rules. An identical message from another publisher can satisfy the match;
  use a per-run topic or unique payload value when causal isolation is required.
- Explicit saved Retain is respected, including zero-byte retained deletion.
  Retained messages received on subscription cannot satisfy Round Trip.

## Isolation and boundaries

Each step generates its own 23-character client ID, clean session and runtime.
The saved interactive client ID, clean-session choice and subscription list are
not used. Last Will is rejected rather than silently transmitted on cancellation.
Endpoint userinfo/query/fragment options are rejected: use explicit credentials,
and do not let upstream URL options override finite-session policy.

Templates use the same request/environment/dataset precedence and payload codec
as existing workflows. Missing values, invalid payloads, TLS profile failures
and adapter validation failures stop before connecting. Passwords must be
explicitly available; a removed credential never becomes anonymous implicitly.
An intentionally anonymous request remains anonymous on credential-excluding
export. Authenticated exports record excluded authentication and cannot silently
fall back. Certificate references remain installation-local and must be rebound
after import; isolated portable runs do not read arbitrary certificate files.

Connect, preparation, subscribe, publish and receive share the whole-step Runner
deadline. Adapter confirmation waits are additionally capped at ten seconds.
The scenario inspects at most 256 events and 1 MiB cumulative received payload;
outbound payloads use the existing 256 KiB cap. These are admission/inspection
limits, not a whole-process RSS guarantee. Runtime queues remain bounded.

Stop, timeout and any transport error end the scenario without application
retry/reconnect or publish replay. After any outcome, the Runner awaits runtime
shutdown with a separate five-second cleanup grace period. Cleanup failure stops
the run and cannot be reported as success. Interactive clients and independently
started services are not borrowed, stopped or reconfigured.

## Persistence and reporting

Profiles and portable bundles retain typed rules and saved definitions, not live
connection state. Reports contain fixed outcome text, protocol, timing and rule
results; no topics, credentials, payload bodies or extracted values are added.
Expected assertion values remain explicit saved user content. GUI and CLI reuse
the same executor, dataset preparation and JSON/JUnit report pipeline.
