# Rustman

Rustman is a native, local-first API and industrial protocol client written in
Rust. The desktop uses GPUI Kit; protocol execution, business
logic, persistence, and simulators are isolated behind typed Rust interfaces.

## Features

- HTTP requests with parameters, headers, authentication, bodies, scripts,
  cookies, cancellation, history, import, and export.
- GraphQL queries, schema introspection, and subscriptions.
- Native gRPC unary and streaming calls with descriptor-driven authoring.
- Saved multi-protocol run profiles, assertions, extraction, and a headless Runner.
- WebSocket, Server-Sent Events, Socket.IO, MQTT, raw TCP, and UDP sessions.
- Experimental NATS Core messaging, scoped TLS/session authentication and limited
  existing-resource JetStream workflows; see [scope and limits](docs/design/nats-core-workspace.md).
- Experimental Redis typed reads, separate PubSub and reviewed single-key writes;
  trusted IP/plaintext only, no automatic replay. See [limits](docs/design/redis-debugging.md).
- Local simulation services for supported network protocols.
- Industrial protocol clients and deterministic simulators.
- Experimental SNMP v2c numeric reads, independent read-only agents and bounded
  Trap/Inform workspaces; see [workflows and limitations](docs/snmp-workflows.md).
- Experimental IEC 104 telemetry, explicitly enabled direct controls and a live
  configurable loopback station. Local control termination is unverified; see
  [capability limits](docs/capabilities.md#iec-104).
- Turso-backed local persistence owned by an isolated Rust service.
- A modern native desktop interface with light and dark themes.

## Architecture

| Layer | Location | Responsibility |
| --- | --- | --- |
| Desktop | `src/gui` | GPUI views, view state, intents, and presentation |
| Headless Runner | `rustman-core/apps/rustman-runner` | Explicit-scope CLI over shared workflow services |
| Runner composition | `rustman-core/crates/rustman-runner-host` | Shared GUI/CLI transport and executor assembly |
| Application | `rustman-core/crates/rustman-application` | Use cases, catalogs, sessions, history, and ports |
| Protocol runtime | `rustman-core/crates/rustman-protocol-runtime` | Adapter selection and protocol lifecycle |
| Network | `rustman-core/crates/rustman-network` | Typed API, messaging and raw-transport adapters; see the [capability inventory](docs/capabilities.md) |
| Storage | `rustman-storage` | Turso owner process and persistence implementation |
| Industrial | `rustman-iot` | Industrial protocol clients, codecs, and simulators |
| Simulators | `rustman-core/crates/rustman-simulator` | Local network protocol services |

See [Industrial Services](docs/industrial-local-services.md) for simulator profiles, data
models, and runtime diagnostics.

The desktop depends on application ports rather than protocol or database
implementation details. Service processes are supervised by the desktop during
normal development and packaged launches.

## Getting started

Rustman is an alpha desktop application. The project pins Rust 1.100.0 and
uses GPUI Kit 0.13.0 with GPUI Fast 0.1.22. From the repository root, build
and start the desktop with its local service executables.

```sh
scripts/rustman/run-dev.sh
```

Start with the [local HTTP walkthrough](docs/release/native-beta-guide.md).
The [desktop guide](docs/release/alpha-guide.md) covers keyboard shortcuts,
imports and workspace behavior. Review the [connection settings](docs/release/connection-settings.md)
and [credential storage policy](docs/design/credential-persistence.md) before
using sensitive data.

## Guides

- [Client and service workflows](docs/client-service-quickstart.md)
- [Local network services](docs/local-network-services.md)
- [Industrial point lists](docs/industrial-point-lists.md) and [trends](docs/industrial-trends.md)
- [Reusable profiles and headless execution](docs/design/reusable-workflows.md)
- [Scenario Runner](docs/design/scenario-workflows.md) and [portable examples](docs/examples/daily-workflows/README.md)
- [Workspace backup and restore](docs/design/workspace-backup.md)

## Development

Run the development checks from the repository root after fetching the
locked dependencies. The [development guide](docs/development-paths.md)
covers the shared Cargo target, local configuration and isolated runtime data.

```sh
bash scripts/rustman/verify-dev.sh checks
bash scripts/rustman/verify-dev.sh network
bash scripts/rustman/verify-dev.sh realtime
```

## Packaging

To build the macOS bundle, run these scripts from the repository root.

```sh
scripts/rustman/build-release.sh
scripts/rustman/package-macos.sh
```

The packaging script prints the absolute path of the resulting application.

## License and attribution

Rustman is derived from [ATAC](https://github.com/Julien-cpsn/ATAC) by
Julien Caposiena and contributors. The original copyright and MIT license
are preserved in [LICENSE](LICENSE). Third-party components retain their own
licenses and notices. See the [industrial protocol notices](rustman-iot/THIRD_PARTY_NOTICES.md)
and [dependency inventory](docs/design/dependency-maintenance.md).
