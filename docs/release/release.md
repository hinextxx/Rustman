Rustman is a native desktop workspace for testing APIs, inspecting live messages and working with industrial devices. This first release includes the desktop app, local simulators and a headless scenario runner.

[Client screenshots](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#client-gallery) · [Protocol matrix](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#protocol-support) · [Examples](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/docs/examples/README.md)

## Install Rustman

Download one package and compare its SHA-256 with the matching line in **SHA256SUMS** before opening it.

| Platform | File | Installation |
| --- | --- | --- |
| macOS · Apple silicon | `Rustman-0.1.0-macos-arm64.dmg` | Open the DMG. Drag Rustman onto Applications and eject the disk. |
| macOS · Intel | `Rustman-0.1.0-macos-x86_64.dmg` | Use the Intel image and follow the same steps. |
| Windows · x64 | `Rustman-0.1.0-windows-x86_64.zip` | Extract the folder and run `rustman.exe`. |
| Linux · x86-64 | `Rustman-0.1.0-linux-x86_64.tar.gz` | Extract the folder and run `./rustman` in an X11 session. Built on Ubuntu 24.04. |

The macOS app is version 0.1.0, build 2. Both Mac builds use ad hoc signing and have no Apple Developer ID signature or notarization. Windows and Linux builds are unsigned. Your OS may block the app. Keep all helper executables together. [Verification commands](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#quick-start)

## First request

Start **Network Services → HTTP** on `127.0.0.1:0`. Copy the **Hello** endpoint, send a REST **GET** to it and look for **200 OK**. Stop the service when finished.

## What to explore

- **API clients** — Send HTTP(S) requests, browse GraphQL schemas and call gRPC services using reflection or protobuf files.
- **Live traffic** — Inspect WebSocket, SSE, Socket.IO, MQTT and CoAP traffic, or exchange raw TCP, UDP and serial payloads.
- **Device workflows** — Poll and chart Modbus TCP/RTU points, browse OPC UA nodes and work with EtherNet/IP, BACnet/IP, Siemens S7, Omron FINS and Mitsubishi MC.
- **Repeatable checks** — Save requests, run scenarios locally and export JSON or JUnit reports.

## Desktop changes

The desktop now uses GPUI Kit 1.0.0 with GPUI Fast 0.1.23. Settings and workspace paths have distinct accessibility labels, fixing a crash when opening Settings with assistive technology active.

## Known limitations

NATS, Redis, SNMPv2c, DL/T 645-2007 and IEC 104 have [limited experimental coverage](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#experimental-protocols). The local MQTT broker is experimental. Screenshots use simulated data. Local exchanges do not establish compatibility with external devices.

Use disposable credentials for demos. [Review saved data](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/docs/design/credential-persistence.md) before sharing a workspace. [Third-party notices](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/rustman-iot/THIRD_PARTY_NOTICES.md) are included in each package.
