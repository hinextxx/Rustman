<h1 align="center">Rustman</h1>

<p align="center">
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.de.md">Deutsch</a>
</p>

<p align="center">
  <strong>A native, local-first workspace for APIs, live traffic and industrial devices.</strong><br>
  Send a request, simulate the other end and turn the exchange into a repeatable check.
</p>

<p align="center">
  <strong><a href="https://github.com/hinextxx/Rustman/releases/latest">Download Rustman</a></strong> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#interface-languages">Languages</a> ·
  <a href="#highlights">Highlights</a> ·
  <a href="#client-gallery">Client gallery</a> ·
  <a href="#protocol-support">Protocols</a> ·
  <a href="docs/examples/README.md">Examples</a> ·
  <a href="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml">Builds</a> ·
  <a href="#star-history">Star history</a>
</p>

<p align="center">
  <a href="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml"><img alt="Build and verification" src="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/hinextxx/Rustman/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/hinextxx/Rustman?style=flat-square&amp;label=release"></a>
  <a href="https://github.com/hinextxx/Rustman/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/hinextxx/Rustman?style=flat-square"></a>
  <a href="#quick-start"><img alt="macOS, Windows and Linux" src="https://img.shields.io/badge/macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-5651b9?style=flat-square"></a>
</p>

<p align="center">
  <a href="rust-toolchain.toml"><img alt="Rust 1.100.0" src="https://img.shields.io/badge/Rust-1.100.0-b84b23?style=flat-square"></a>
  <a href="Cargo.toml"><img alt="GPUI Kit 1.1.0" src="https://img.shields.io/badge/GPUI_Kit-1.1.0-147877?style=flat-square"></a>
  <a href="Cargo.lock"><img alt="GPUI Fast 0.1.24" src="https://img.shields.io/badge/GPUI_Fast-0.1.24-147877?style=flat-square"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/License-MIT-2563ac?style=flat-square"></a>
</p>

[![A saved REST request for plant telemetry with query parameters and a formatted 200 OK JSON response](docs/images/rest.png)](docs/images/rest.png)

<p align="center"><em>Inspect a telemetry response alongside the request that produced it. All screenshots use local demo data.</em></p>

## Highlights

- **Work in three languages.** Switch between English, 简体中文 and Deutsch without restarting. Each workspace remembers its own language.
- **Explore an API.** Edit REST requests, browse a GraphQL schema or use gRPC reflection to call a streaming method. Save requests in collections and reuse environment variables, cookies and scripts.
- **Follow a conversation.** Inspect WebSocket frames, SSE events, Socket.IO messages and MQTT topics. Work with CoAP, raw TCP, UDP and serial data in the same desktop app.
- **Simulate a peer.** Serve a custom HTTP response, try a WebSocket echo or start a Modbus station with editable registers. Clients and services have independent settings and lifecycles.
- **Track a device.** Organize industrial points, monitor OPC UA values and plot trends. Use local simulators to explore a workflow before connecting to hardware.
- **Repeat a check in CI.** Save assertions and extraction rules, run a scenario in the desktop and use the headless Runner to produce JSON and JUnit reports.
- **Keep work local.** A dedicated storage process saves workspace data in Turso. Preview imports from cURL, Postman and OpenAPI, or back up a workspace for later use.

## Client gallery

Select any screenshot to open it at full resolution. These examples use Rustman's native macOS interface and local services.

| GraphQL · Schema explorer | gRPC · Service reflection |
| :--- | :--- |
| [![StationOverview query, QueryRoot schema explorer and JSON response](docs/images/graphql-client.png)](docs/images/graphql-client.png) | [![gRPC Echo method discovered by reflection with its JSON request and successful response](docs/images/grpc-client.png)](docs/images/grpc-client.png) |
| Browse the schema while editing a query and inspect the returned fields. | Discover a method, validate the message and inspect the reply, headers and trailers. |

| WebSocket · Live messages | Modbus TCP · Point lists and trends |
| :--- | :--- |
| [![Pump pressure sent as JSON with the matching WebSocket echo in the traffic log](docs/images/websocket-client.png)](docs/images/websocket-client.png) | [![Modbus client polling four points across two units and plotting three independent trends](docs/images/modbus-trends.png)](docs/images/modbus-trends.png) |
| Follow a JSON message from the editor through the transport to the server echo. | Compare raw and scaled readings with separate temperature, pressure and speed charts. |

### Local services

| [Network services](docs/local-network-services.md) | [Industrial services](docs/industrial-local-services.md) |
| :--- | :--- |
| [![HTTP service running on a loopback port with a configurable route](docs/images/services.png)](docs/images/services.png) | [![Modbus TCP simulator with temperature, pressure, line speed and enable points](docs/images/industrial.png)](docs/images/industrial.png) |
| Configure routes and copy a running endpoint. | Edit point values on a simulated Modbus TCP device. |

## Quick start

Choose your build from [GitHub Releases](https://github.com/hinextxx/Rustman/releases). Check its SHA-256 against `SHA256SUMS` from the same release before opening it.

| Platform | Download suffix | Install |
| --- | --- | --- |
| macOS · Apple silicon | `macos-arm64.dmg` | Open the disk image, drag **Rustman** to **Applications** and eject the disk. |
| macOS · Intel | `macos-x86_64.dmg` | Use the Intel image and follow the same steps. |
| Windows · x64 | `windows-x86_64.zip` | Extract the entire folder and run `rustman.exe`. |
| Linux · x86-64 | `linux-x86_64.tar.gz` | Extract the folder and run `./rustman` in an X11 session. Built on Ubuntu 24.04. |

On a Mac, **About This Mac** shows either an Apple chip or an Intel processor. Use `shasum -a 256 Rustman-*.dmg` to check the downloaded file. On Windows use `Get-FileHash Rustman-*.zip` in PowerShell. On Linux use `sha256sum Rustman-*.tar.gz`.

The macOS app uses ad hoc signing and has no Apple notarization. The Windows and Linux archives are unsigned. Your OS may block the app. Keep all helpers beside the executable when using a portable build. Windows and Linux have automated archive and workflow checks. Interactive desktop validation is currently limited to macOS.

### Software updates

From **v0.1.2** onward you can update in the app. If you have v0.1.1 or earlier, install the latest stable version once using the installer or portable archive listed above. The `.full.tar.gz` and `.delta.tar.gz` files are for the updater.

Open **Settings → General → Software updates** to check for a stable release or turn off startup checks for this workspace. Review the notes, choose **Download update**, then **Install and restart**. Rustman verifies the signed release metadata, tries a smaller matching delta when available and falls back to a full update if necessary. Keep the original `Rustman.app` or `Rustman` folder name and store personal files outside it. [Update and recovery guide](docs/release/software-updates.md)

### Interface languages

Starting with **v0.1.1**, open the gear icon in the sidebar and choose a language in the first section. Select a screenshot to see the same REST request in each language.

| English | 简体中文 | Deutsch |
| :--- | :--- | :--- |
| [![REST editor in English](docs/images/rest-en.png)](docs/images/rest-en.png) | [![简体中文 REST 请求编辑器](docs/images/rest-zh-CN.png)](docs/images/rest-zh-CN.png) | [![REST-Editor auf Deutsch](docs/images/rest-de.png)](docs/images/rest-de.png) |
| Settings → General → Language | 设置 → 常规 → 语言 | Einstellungen → Allgemein → Sprache |

**Follow system** uses your preferred supported language at startup and falls back to English. Switching languages leaves request content, scripts, protocol values and saved names unchanged. Some diagnostics and third-party controls still use English.

### Build from source

Install Xcode with its command line tools, Python 3 and [rustup](https://rustup.rs/). The launcher uses the pinned Rust toolchain and builds the desktop and its workers together.

```sh
git clone https://github.com/hinextxx/Rustman.git
cd Rustman
./scripts/rustman/run-dev.sh
```

### Send your first request

Try both sides of a request on your Mac without an external API or credentials.

1. Open **Network Services → HTTP**, keep `127.0.0.1:0` and click **Start**. The system picks an available port.
2. Copy the displayed **Hello** endpoint. Create a **GET** request in **REST**, paste the URL and click **Send**.
3. Look for **200 OK** and `{"message":"Hello from Rustman"}`. Inspect the response headers or save the request in a collection.
4. Stop the HTTP service when you finish. Copy the new URL if the port changes on the next start.

### Run a repeatable scenario

Import [ci-workflow.json](docs/examples/ci-workflow.json) as a workflow bundle in **Collections**. Open **Run collection**, load **CI smoke** and click **Run**. The example starts its own HTTP service, checks a `201` response and a JSON value, then stops the service. Both assertions should pass.

See the [headless Runner example](docs/examples/README.md) for the equivalent CLI command and [more examples](docs/examples/daily-workflows/README.md) for MQTT, SSE, OPC UA and Modbus.

> [!IMPORTANT]
> Saved requests, history, scripts and exports can contain plaintext credentials. Use disposable values for demos and review the [credential storage policy](docs/design/credential-persistence.md) before sharing workspace data.

## Protocol support

Each client can target an independent peer. The last column describes the separate service you can start in Rustman for local experiments. See the [capability matrix](docs/capabilities.md) for transport, security and operation limits.

| Protocol | Client workflow | Local service |
| --- | --- | --- |
| HTTP / HTTPS (REST) | Requests, authentication, scripts, cookies and response inspection | Custom routes, response sequences and optional mutual TLS |
| GraphQL | Introspection, queries, mutations and subscriptions | Fixed schema with queries, mutations and a subscription |
| gRPC | Reflection or `.proto` import, unary and all three streaming modes | Reflection, demo methods and selected custom responses |
| WebSocket / WSS | Text and binary frames, subprotocols and traffic inspection | Echo, push and manual events over WS |
| Server-Sent Events (SSE) | Event filtering and reconnection | Event stream and manual events |
| Socket.IO | Namespaces, events and acknowledgements | Event server and manual events |
| MQTT | Publish and subscribe, inspect payloads and acknowledgements | Experimental broker with delivery QoS limitations |
| CoAP | UDP requests, blockwise transfer and Observe | Configurable resources |
| TCP / UDP | Text and hex payloads, bounded receive logs | TCP listener and UDP responder |
| Raw serial | Framing, exact bytes and bounded reads | External serial peer |
| Modbus TCP / RTU | Registers, coils, point lists, polling and trends | Device models and dynamic values |
| OPC UA | Browse nodes, read and write values, monitor subscriptions | Nodes and simulated values |
| EtherNet/IP · Siemens S7 · Omron FINS · Mitsubishi MC | Protocol-specific tags or addresses, point lists and selected reads and writes | Separate simulator for each protocol |
| BACnet/IP | Browse objects, inspect properties and monitor values | Object and property model |

### Experimental protocols

Use a trusted lab for the following workflows. A successful loopback check covers only the local exchange. Verify the required operations with the intended peer before relying on them.

| Experimental feature | Current scope |
| --- | --- |
| [NATS](docs/design/nats-core-workspace.md) | Core messaging and selected JetStream operations on an external broker with existing resources |
| [Redis](docs/design/redis-debugging.md) | Typed reads, PubSub and reviewed single-key writes. Connect by IP with TLS, optional mutual TLS and session-only ACL credentials, or use anonymous plaintext on a trusted network. |
| [SNMP](docs/snmp-workflows.md) | v2c numeric reads, a read-only agent and bounded Trap/Inform workflows |
| [DL/T 645-2007](docs/capabilities.md) | Read-only operations over serial or transparent TCP and local meter simulation |
| [IEC 104](docs/capabilities.md#iec-104) | Telemetry and opt-in direct controls in a trusted lab. Control completion on the local station remains unverified. |

## Guides

| Task | Start here |
| --- | --- |
| Navigate the desktop | [Shortcuts and collections](docs/release/desktop-guide.md) · [Connection settings](docs/release/connection-settings.md) |
| Connect a client or start a service | [Client and service walkthrough](docs/client-service-quickstart.md) · [Local HTTP example](docs/release/getting-started.md) |
| Inspect industrial data | [Point lists](docs/industrial-point-lists.md) · [Trends](docs/industrial-trends.md) |
| Automate a workflow | [Run profiles](docs/design/reusable-workflows.md) · [Scenario Runner](docs/design/scenario-workflows.md) |
| Move a workspace | [Backup and restore](docs/design/workspace-backup.md) |

<details>
<summary><strong>Architecture and development</strong></summary>

The desktop and headless Runner share application services. The desktop supervises separate storage, industrial, simulation and script workers.

| Component | Source |
| --- | --- |
| Native views, state and presentation | [Desktop](src/gui) |
| CLI and executor assembly | [Runner](rustman-core/apps/rustman-runner) · [Runner host](rustman-core/crates/rustman-runner-host) |
| Use cases, sessions and ports | [Application](rustman-core/crates/rustman-application) · [Protocol runtime](rustman-core/crates/rustman-protocol-runtime) |
| Transport adapters and local services | [Network](rustman-core/crates/rustman-network) · [Simulators](rustman-core/crates/rustman-simulator) |
| Industrial clients and simulators | [Industrial](rustman-iot) |
| Local database and persistence | [Storage](rustman-storage) |

From the repository root, fetch the locked dependencies and run the development checks.

```sh
bash scripts/rustman/verify-quality.sh fetch
bash scripts/rustman/verify-dev.sh all
```

See the [development guide](docs/development-paths.md) for shared build paths and isolated data. For a macOS package, run `scripts/rustman/build-release.sh` followed by `scripts/rustman/package-macos.sh`.

</details>

## Star history

<a href="https://www.star-history.com/?repos=hinextxx%2FRustman&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=hinextxx/Rustman&amp;type=date&amp;theme=dark&amp;legend=top-left">
    <img alt="Rustman stars over time on Star History" src="https://api.star-history.com/chart?repos=hinextxx/Rustman&amp;type=date&amp;legend=top-left" width="100%">
  </picture>
</a>

## Acknowledgments

**Inspired by [Hoppscotch](https://github.com/hoppscotch/hoppscotch).** Thank you to the Hoppscotch team and contributors for the request editor and API testing workflows that inspired Rustman's desktop interface.

## License and attribution

Rustman is derived from [ATAC](https://github.com/Julien-cpsn/ATAC) by Julien Caposiena and contributors. The original copyright and MIT license are preserved in [LICENSE](LICENSE). Third-party components retain their own licenses and notices. See the [industrial protocol notices](rustman-iot/THIRD_PARTY_NOTICES.md) and [dependency inventory](docs/design/dependency-maintenance.md).
