# Getting started with Rustman

Use harmless loopback data in an isolated workspace. Rustman is still a development
build, not a notarized public release or a production simulator. Consult the
[capability inventory](../capabilities.md).

## Build and run

Use Rust 1.100.0. From the source checkout, `scripts/rustman/run-dev.sh` builds and
locates the required workers using the shared default-dev target. Packaging is a
separate explicit release task, not a routine verification requirement. All tools
follow the configured external build/run/evidence paths; see
[artifact paths](../development-paths.md).
Do not move a running app or share a live workspace between installations.

## HTTP in the desktop

1. Open Network Services > HTTP. Use an explicit loopback bind such as `127.0.0.1:0`.
2. Click Start. Copy the displayed Hello endpoint. This does not open/configure a client.
3. In REST, create a request, choose GET, paste that endpoint and click Send.
   Expect HTTP 200 and a JSON greeting; inspect Raw and Headers.
4. Save explicitly and reopen the request from Collections. Recovery drafts are
   not a substitute for Save. Local servers do not auto-start after reopening.
5. To customize a response, stop HTTP, add an enabled route with a method/path,
   status, headers and body, then restart. Use the newly displayed ephemeral port.
6. Stop owned services when finished. Never enable network exposure merely to
   test a local request.

## Realtime and schemas

- Network Services > WebSocket provides an independent listener. Start it and copy
  its endpoint; configure Realtime > WebSocket separately. Connect, send a small
  text payload, inspect its echo, then Disconnect and stop the service.
- Configure a GraphQL client explicitly using an external endpoint or the endpoint
  copied from the independent GraphQL service. Connect loads schema; Run executes
  the selected query. The explorer supports search, type selection and refresh.
  An unverified schema badge after input/connection changes is intentional.
- gRPC offers local reflection and the demo Echo method. Importing descriptors
  and entering payload text do not send traffic; invoke explicitly.
- MQTT, SSE, Socket.IO, TCP and UDP have separate bounded clients and local
  services. Their timeout, TLS and authentication controls are protocol-specific,
  not interchangeable promises of identical behavior.
- Industrial Services and Industrial clients are independent too. See [SNMP workflows](../snmp-workflows.md)
  for the read-only agent and one-shot notification roles. Reopening never starts
  a listener or replays a saved request.

## A portable GUI-to-CLI workflow

The committed `docs/examples/ci-workflow.json` starts its own run-owned HTTP
fixture, receives a configured 201 response and evaluates two assertions. It
requires no account, public endpoint, existing database or credential input.

1. In Collections, open the import menu and choose the workflow-bundle action.
   Select the example file and inspect the preview before importing.
2. Open the imported collection's Run collection action, select CI smoke and Load.
   Review Rules and Fixtures; Run should show Passed and two assertions.
3. Export Bundle with credentials excluded to a new explicit file. This is a
   definition export, not a report export. Do not assume arbitrary payload text
   is secret-scanned.
4. Replay the original or exported file with the bundled `rustman-runner` in
   `Rustman.app/Contents/Resources`, or the executable from the configured target:

```sh
rustman-runner --storage-worker /absolute/path/to/rustman-storaged \
  run-bundle --input /absolute/path/to/ci-workflow.json \
  --profile 1 --junit /absolute/new/report.xml
```

JSON remains on stdout; JUnit is an explicit optional destination. Use a new
output path because existing files are not silently overwritten. Inspect the
exit code and report status. The portable CLI selects a one-based profile number
from `inspect-bundle --input FILE`, not the GUI's profile name.
Pass the trusted bundled `rustman-storaged` explicitly; CLI storage discovery is
deliberately not implicit. The desktop locates its own bundled helpers separately.
See [CLI reports](../design/runner-ci-reports.md)
for independent output failures and supported options.

Runtime Inputs can supply private variable/API-key values and bounded JSON rows.
They are consumed for that run, not saved into a profile or exported bundle.
Saved definitions, scripts, ordinary Basic/Bearer fields and arbitrary body text
have different persistence rules; see [credential policy](../design/credential-persistence.md).

## Workspace safety

Settings > Native Storage exposes workspace preview/selection and archive tools.
Backup inspection is inert; restore creates a new inactive directory. Switching
is a separate explicit action that first closes owned work and relaunches.
Keep backups private: they are plaintext. If a selected directory disappears,
use recovery rather than deleting a lock or modifying a running database.
