# Rustman Desktop Guide

## First Run: No External Service Required

1. Launch the packaged Rustman application. Its bundled workers start automatically.
2. Open **Network Services** and select **HTTP**. Keep `127.0.0.1:0`
   so the system selects a free loopback port, and click **Start**.
3. Copy the Hello endpoint and paste it into a new REST GET request.
4. Click **Send**. Expect `200 OK` and a JSON greeting. Inspect Raw or Headers too.
5. Click **Save**. Restart Rustman and confirm the request remains in Collections.
6. Local services deliberately do not restart listeners automatically. Start HTTP
   again and use its new endpoint before resending; the ephemeral port can change.
7. Stop the service when finished. GraphQL, WebSocket, SSE, Socket.IO, MQTT, TCP and UDP
   have equivalent local fixtures under the same module.

Draft recovery is separate from explicit Save. Closing a dirty native request asks
before discarding edits. Save creates the saved revision used by later discard/reload.
Secrets unavailable after restart must be re-entered; do not assume credentials are
durable merely because a request definition was restored.

## Keyboard Actions

On macOS use Command; on other desktop targets use Control. These are application
bindings; platform certification beyond macOS is not implied.

| Shortcut | Action |
| --- | --- |
| Command-S | Save the active network request; save GUI configuration in non-request modules |
| Command-Enter | Send/run, or the active realtime connect/emit/publish action |
| Command-Option-U | Focus the active endpoint input |
| Command-T / Command-W | New/close REST, GraphQL, TCP or UDP request tab |
| Command-Option-Right / Left | Next/previous REST, GraphQL, TCP or UDP request tab |
| Command-1 through 7 | REST, GraphQL, Realtime, Network Services, Industrial, Industrial Services, Settings |

## Import, Environment, and Export

Reviewed imports support qualified cURL commands, Postman collections/environments,
and OpenAPI 3.0 request templates. Use the Collections import menu or the REST Send
menu for cURL; use the Environments import button for a Postman environment.

Review the source, counts, name changes and conversion diagnostics before confirming
the atomic import. Name conflicts reject by default; choose **Import as copies**
explicitly to generate new names without overwriting existing items. **Back to source**
retains edits after a blocked review. Single documents can be edited in the dialog;
for a cURL folder, edit files externally and use **Reload source**. Cancel writes
nothing. An uncertain storage acknowledgement requires workspace reload before retry.

Unsupported security or request semantics block conversion, including insecure
cURL TLS options, enabled Postman scripts, unmapped inherited transport behavior,
and advanced OpenAPI authentication or serialization. Warnings describe accepted
omissions such as saved responses or template generation. Import does not execute
requests/scripts, read referenced payload files or select an environment. Source
credentials are ordinary workspace values, not an encrypted secret vault.

Select an environment explicitly when needed before Send or export. Substitution
uses a captured environment and request variables without replacing the stored
URL template.

Code export currently targets HTTP requests, not a full workspace/collection exchange
format. cURL preserves redirect policy and millisecond request timeout. It is not a
roundtrip format for scripts, binary bodies, every security setting, or other protocols.
Raw HTTP/cURL refuse bodies that their text representation cannot preserve. Generated
clients may contain resolved credentials: inspect them before sharing.

See the [current capability inventory](../capabilities.md) for supported controls and limits.

## Current Limitations

- No cloud/team synchronization or claim of complete Hoppscotch feature parity.
- Workspace HTTP/HTTPS proxies are configured in Settings and enabled per REST
  request. An unconfigured proxy fails explicitly rather than silently using a direct connection.
- HTTP cookies are in-memory for the current application session, not a durable jar.
- Protocol timing, authentication and TLS controls differ; consult the connection matrix.
- Local services are bounded development simulators, not production servers. Industrial
  fixtures validate supported operations, not every physical device/vendor combination.
- The macOS package is ad-hoc signed for local testing, not notarized for distribution.
  The [download guide](../../README.md#quick-start) covers both Mac architectures.
  Windows and Linux portable packages have automated workflow checks. Interactive
  desktop and screen reader behavior on those platforms need separate validation.
- Very short response panes can still clip an empty-state documentation hint while request
  settings are expanded; collapse settings for more space. Responsive polish remains ongoing.
- Response bodies, event logs, scripts, and exports are inspectable and may contain secrets;
  diagnostic URL redaction is not global payload redaction.
