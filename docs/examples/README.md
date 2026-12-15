# Portable CI smoke workflow

`ci-workflow.json` starts one automatic-port loopback HTTP service, checks a
configured status 201 and JSON boolean response, then closes the owned service.
It requires no GUI, public endpoint, credentials or existing workspace database.

Use trusted packaged executables and explicit report destinations:

```sh
rustman-runner --storage-worker /path/to/rustman-storaged run-bundle \
  --input docs/examples/ci-workflow.json \
  --report ./ci-report.json \
  --junit ./ci-report.xml
```

JSON remains on stdout even when a file export fails. Exit codes: 0 completed,
1 failed checks/execution, 2 invalid input/preflight, 3 canceled, 4 output/cleanup
failure. Inspect available outputs after an error; do not automatically retry a
workflow that may already have sent requests.

For datasets, explicitly supply bounded JSON through `--inputs-stdin`; see
`../design/runner-datasets.md`. Never place credential values in command arguments
or commit them in workflow examples. CI consumers should publish the specified
JUnit file and retain JSON as the canonical result. JUnit request names are saved
user content, not secret-scanned data.

## Native daily workflows

See [daily workflow examples](daily-workflows/README.md) for independent service
configurations and portable HTTP, MQTT, SSE, secure OPC UA and Modbus TCP/RTU
scenarios. These are distinct from the managed-fixture CI smoke bundle above.
