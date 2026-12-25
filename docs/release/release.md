Read the guide in [English](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md) · [简体中文](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.zh-CN.md) · [Deutsch](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.de.md)

Rustman v0.1.1 adds a language switcher to the native desktop app. Open **Settings → General → Language** and choose **English**, **简体中文** or **Deutsch**. The change is immediate and each workspace remembers your choice.

- **Follow system** selects a supported language at startup and falls back to English.
- Switching languages updates navigation, request editors, service controls, point tables and keyboard shortcuts. Request content, scripts and saved names keep their original text.
- The desktop now uses GPUI Kit 1.1.0 and GPUI Fast 0.1.24. Keyboard shortcut rows and REST settings have distinct accessibility IDs to prevent crashes when assistive technology is active.

[Compare the three interfaces](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#interface-languages) · [Client screenshots](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#client-gallery) · [Protocol matrix](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#protocol-support) · [Examples](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/docs/examples/README.md)

## Install Rustman

Download one package and compare its SHA-256 with the matching line in **SHA256SUMS** before opening it.

| Platform | File | Installation |
| --- | --- | --- |
| macOS · Apple silicon | `Rustman-0.1.1-macos-arm64.dmg` | Open the DMG. Drag Rustman onto Applications and eject the disk. |
| macOS · Intel | `Rustman-0.1.1-macos-x86_64.dmg` | Use the Intel image and follow the same steps. |
| Windows · x64 | `Rustman-0.1.1-windows-x86_64.zip` | Extract the folder and run `rustman.exe`. |
| Linux · x86-64 | `Rustman-0.1.1-linux-x86_64.tar.gz` | Extract the folder and run `./rustman` in an X11 session. Built on Ubuntu 24.04. |

The macOS app is version 0.1.1, build 3. Both Mac builds use ad hoc signing and have no Apple Developer ID signature or notarization. Windows and Linux builds are unsigned. Your OS may block the app. Keep all helper executables together. [Verification commands](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#quick-start)

## First request

Start **Network Services → HTTP** on `127.0.0.1:0`. Copy the **Hello** endpoint, send a REST **GET** to it and look for **200 OK**. Stop the service when finished.

## Known limitations

Some diagnostics and third-party controls still use English.

NATS, Redis, SNMPv2c, DL/T 645-2007 and IEC 104 have [limited experimental coverage](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#experimental-protocols). The local MQTT broker is experimental. Screenshots use simulated data. Local exchanges do not establish compatibility with external devices.

Use disposable credentials for demos. [Review saved data](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/docs/design/credential-persistence.md) before sharing a workspace. [Third-party notices](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/rustman-iot/THIRD_PARTY_NOTICES.md) are included in each package.
