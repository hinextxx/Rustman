Read the guide in [English](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md) · [简体中文](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.zh-CN.md) · [Deutsch](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.de.md)

Rustman v0.1.3 improves update recovery. If you have v0.1.2, open **Settings → General → Software updates**, review the notes and choose **Download update**. For v0.1.1 and earlier, use a manual package below.

- The updater tries a smaller verified delta when one matches your installation. If the delta is damaged, it can fetch the complete update. Out of space or missing write access? Rustman now stops before trying a larger download.
- Recovery messages in English, Simplified Chinese and German explain how to handle connection, storage, permission and signature failures.
- The verified update now shows the package type and size actually selected, including a full package downloaded after a failed delta.
- Close other Rustman instances, then choose **Install and restart**. Rustman saves drafts, closes connections and keeps the old installation until the new one confirms startup.

Use one of the four packages below for manual installation. The additional full and delta archives, JSON feeds and signatures are for the updater. [Update and recovery guide](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/docs/release/software-updates.md)

[Compare the three interfaces](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#interface-languages) · [Client screenshots](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#client-gallery) · [Protocol matrix](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#protocol-support) · [Examples](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/docs/examples/README.md)

## Install Rustman

Download one package and compare its SHA-256 with the matching line in **SHA256SUMS** before opening it.

| Platform | File | Installation |
| --- | --- | --- |
| macOS · Apple silicon | `Rustman-0.1.3-macos-arm64.dmg` | Open the DMG. Drag Rustman onto Applications and eject the disk. |
| macOS · Intel | `Rustman-0.1.3-macos-x86_64.dmg` | Use the Intel image and follow the same steps. |
| Windows · x64 | `Rustman-0.1.3-windows-x86_64.zip` | Extract the folder and run `rustman.exe`. |
| Linux · x86-64 | `Rustman-0.1.3-linux-x86_64.tar.gz` | Extract the folder and run `./rustman` in an X11 session. Built on Ubuntu 24.04. |

The macOS app is version 0.1.3, build 5. Both Mac builds use ad hoc signing and have no Apple Developer ID signature or notarization. Windows and Linux builds are unsigned. Your OS may block the app. Keep all helper executables together. [Verification commands](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#quick-start)

## First request

Start **Network Services → HTTP** on `127.0.0.1:0`. Copy the **Hello** endpoint, send a REST **GET** to it and look for **200 OK**. Stop the service when finished.

## Known limitations

Some diagnostics and third-party controls still use English.

NATS, Redis, SNMPv2c, DL/T 645-2007 and IEC 104 have [limited experimental coverage](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/README.md#experimental-protocols). The local MQTT broker is experimental. Screenshots use simulated data. Local exchanges do not establish compatibility with external devices.

Use disposable credentials for demos. [Review saved data](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/docs/design/credential-persistence.md) before sharing a workspace. [Third-party notices](https://github.com/hinextxx/Rustman/blob/RELEASE_TAG/rustman-iot/THIRD_PARTY_NOTICES.md) are included in each package.
