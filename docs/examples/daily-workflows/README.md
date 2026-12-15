# Daily workflow examples

These are reviewed native `rustman-scenario` packets, not another workflow format.
Import through Runner > Scenario > Import, review the preview, then explicitly
configure and Run. Import creates fresh identities and never connects. The JSON
files contain no PKI material, local device paths, credentials or live endpoint
values. Supply the displayed run-local variables yourself. Numeric industrial
ports are configured in the step form, not through string substitution.

Client scenarios and service configurations are independent. `*.service.json`
files document the simulator API configuration used by the acceptance fixture;
they are not scenario-import files or a promise of a general GUI service-import
picker. Apply their settings in the independent service workspace or pass the DTO
to the existing service API. Starting a service does not configure a client.

## Workflows

| Scenario | Configuration and expected result |
| --- | --- |
| `http-behavior.scenario.json` | Five explicit GET requests: ENDPOINT_1..3 use `/sequence`, ENDPOINT_4 uses `/conditional?mode=ready`, ENDPOINT_5 uses `/conditional`. Configure the independent `http-behavior.service.json` server. Expected statuses: 503, 503, 200, 201, 202. Stop-on-failure is off. The current Runner treats non-2xx as failed before typed response assertions, so the aggregate is intentionally Failed with two failed and three passed steps. There is no retry. Reset the service before repeating this example. |
| `mqtt-command-reply.scenario.json` | ENDPOINT_1 is an MQTT broker URL. A separate device peer consumes `device/commands` and publishes JSON on `device/replies`, echoing `/correlation_id` and setting `ok: true`. The broker alone is not a device responder. Two authored commands, two iterations, four distinct correlations. PUBACK does not establish business success. |
| `http-sse-completion.scenario.json` | ENDPOINT_1 is the completion stream URL and ENDPOINT_2 the HTTP trigger URL. The peer emits named `completed` events with `{ "job": "...", "ok": true }`; the HTTP reply contains the matching `job`. Opens the listener before triggering, buffers early completion, filters stale jobs and closes the listener explicitly. The standalone Axum fixture is the executable peer contract; independent generic HTTP and SSE services do not share an automatic job bus. |
| `modbus-tcp-read.scenario.json` | Set HOST_1..4 to the device host and edit each numeric port (default 502) if necessary. Unit 1: holding:100 uint32=305419896, input:12 int16=-20 with authored scale/offset, coil:3=true, discrete:4=false. Four reads, two iterations. No writes. Separate `modbus-tcp.service.json` records the fixture point configuration. |
| `modbus-rtu-read.scenario.json` | SERIAL_1 is the client device. Configure the independent service on the other PTY endpoint using `modbus-rtu.service.json`; replace its placeholder bind. Virtual PTY, 9600, 8N1, no flow control, unit 1, holding:0 uint16=42. Read-only scenario. For real hardware disable Virtual PTY and deliberately configure actual framing. Virtual serial evidence is not physical RS-485 qualification. |
| `opcua-secure-read.scenario.json` | Set HOST_1, numeric port (default 4840), OPCUA_1_PKI, OPCUA_1_CERTIFICATE and OPCUA_1_PRIVATE_KEY. Read server clock i=2258 over anonymous Basic256Sha256/SignAndEncrypt with explicit mutual trust. Identity files must remain stable during connection. |
| `opcua-secure-notifications.scenario.json` | Same secure inputs; collect two fresh good snapshots of i=2258. This is not a lossless historical stream. The standalone upstream-server fixture creates isolated identities; certificates/private keys are never committed here. |

The secure workflow is not a username/password or Sign-only qualification.
No auto-trust, security downgrade, automatic industrial write, reconnect replay
or background scheduler is implied by any example.

## Run-local input shape

For an example declaring one endpoint, the CLI accepts this on stdin:

```json
{"variables":[{"name":"ENDPOINT_1","value":"mqtt://127.0.0.1:1883"}]}
```

Use `inspect-scenario --input <scenario>` to list declared inputs without running.
Then use `run-scenario-file --input <scenario> --inputs-stdin` with explicit
`--report` and `--junit` destinations in a writable directory.
Do not pass private values as command-line arguments or commit runtime-input files.
The GUI performs the same preparation and fresh execution admission.

## Reproduce internal loopback acceptance

From the repository root, using Bash:

```bash
source scripts/rustman/paths.sh
bash scripts/rustman/verify-scenarios.sh
```

This builds only the shared default-dev target and creates isolated runtime data.
The HTTP, MQTT, SSE, Modbus TCP/RTU and secure OPC UA fixtures export portable
packets, import them into fresh workspaces, configure endpoints explicitly and
execute the imported scenarios through the ordinary host. The MQTT/SSE
`failed-check` cases receive protocol replies but fail the `ok == true` business
rule. Other fixtures cover trust rejection, timeouts, Stop, port rebind and PTY
reopening. No external equipment, full protocol conformance or native GUI result
is claimed by this process evidence.

Files are examples, not portable credentials or trusted external configuration.
Review endpoint destinations and action semantics before running against a peer.
