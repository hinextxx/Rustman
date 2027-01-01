# Software updates

## Updating a desktop installation

In-app updates are available starting with v0.1.2. Install the latest stable version manually if your current version is v0.1.1 or earlier. Keep the installed name `Rustman.app` on macOS or the extracted `Rustman` directory on Windows and Linux. Move the Mac app out of the disk image before opening it. The parent folder must be writable. Use the ordinary DMG, ZIP or Linux archive for manual installation. The additional full and delta archives only work with the updater.

Open **Settings → General → Software updates**. Official packages check the stable release on GitHub after the first successful workspace load. Turn off **Check for updates at startup** in any workspace to make checks manual there. A check requests the platform-specific release feed and its signature over HTTPS. The requests include a Rustman version in the user agent. They do not include workspace data, request history or API credentials.

1. Review the version, release notes and download sizes. Click **Download update**. You can cancel the download.
2. When a smaller delta matches the installed version, Rustman tries it first. Skipped versions, a damaged patch or a mismatched base can require a full download. Allow space for the full archive, the new installation and the existing one. Starting in v0.1.3, cancellation and storage errors stop the transfer without requesting a larger archive.
3. Finish edits and stop other instances. Choose **Install and restart**. Rustman waits for draft persistence and service shutdown. A helper checks the staged application again and replaces the whole tree, including all five helpers.
4. The new desktop confirms its first launch after opening the workspace. If startup fails, the helper attempts to restore and relaunch the previous application. Only application files participate in rollback. Back up important workspaces before upgrading.

### Recovery

- If the feed or signature cannot be verified, retry later or open [Releases](https://github.com/hinextxx/Rustman/releases). Never use an update archive as a manual installer.
- A renamed app, a read-only folder, an unexpected file or an extra folder may prevent updating. Keep workspaces, logs and personal files outside the application tree. Install a fresh copy in a clean writable location if necessary.
- If another instance keeps the same installation open for more than 30 seconds, the helper stops before replacing it. Close all instances and reopen the original app to retry. If the new application fails to confirm startup within two minutes, the helper attempts a rollback.
- If an update was interrupted between directory moves, quit all Rustman instances. Check the hidden `.rustman-update-*/old/` folder beside the application for the previous `Rustman.app` or `Rustman` directory. Preserve both copies before recovery. If the normal location is empty, move the previous application back there. Otherwise use a fresh installation in a separate location. A leftover empty `.rustman-update.lock` is normal. Operating-system locks are released on process exit.

## Release engineering

The trust root is the base64-encoded 32-byte Ed25519 public key in [update-public-key.txt](../../scripts/rustman/update-public-key.txt). Store its matching PKCS#8 PEM private key in the GitHub Actions secret `RUSTMAN_UPDATE_PRIVATE_KEY`. Keep an access-controlled backup outside this repository and the build artifacts. A missing or mismatched secret stops publication. Never expose it to pull requests. Rotating this key requires a transition release trusted by existing clients or a manual reinstall.

The [quality workflow](../../.github/workflows/rust.yml) packages each native installation, including a versioned file inventory. The [release workflow](../../.github/workflows/release.yml) uses successful checks on the same main commit. It reconstructs the full update and compares it to the package provenance. For each platform, it authenticates the previous stable feed and verifies the previous archive before reusing it. The first release with an updater publishes full archives. Subsequent releases can add a direct delta from the previous stable release. A delta includes unchanged file references, compressed binary patches and new or replaced files. CI rebuilds the tree and compares it to the same package evidence before signing. Larger deltas are omitted.

The client verifies the detached signature on the raw JSON bytes before interpreting release metadata. App ID, platform, stable version, versioned asset names, sizes and SHA-256 digests are checked. Only known GitHub HTTPS destinations are accepted. Verification and reconstruction happen in a private staging directory beside the application. The client never extracts arbitrary tar paths. macOS also checks the reconstructed bundle signature, identifier, version and executable name. This update signature does not provide Apple notarization or Windows Authenticode signing.

### Verification

For an update from a published baseline, CI also feeds the reconstructed old installation and the candidate archives through the desktop staging code. A temporary signature authenticates the unpublished candidate in this isolated exercise. The comparison covers the desktop, helpers and resources. A damaged delta must fall back to a verified full archive. The workflow summary lists full and incremental sizes and the bytes saved on each platform. The release signing key is available only in the separate signing step.

Run `bash scripts/rustman/verify-updater.sh` from the repository root on macOS or Linux with Python 3.9+ and OpenSSL 3 available. Set `OPENSSL` to the executable if needed. It uses a disposable key, simulated trees for all four targets and an isolated process exercise. It simulates two consecutive stable releases with local assets. The native Mac fixture uses an ad hoc signature.

Each packaging job on main rebuilds its native desktop from the complete archive and compares it with the package inventory. The previous signed storage worker creates a saved request and a draft. The candidate writes another request. Both workers must read the workspace after a deliberately failed first launch and rollback. The old desktop process in the handoff is a fixture. The new desktop and both storage workers are packaged binaries.

Where the hosted runner has a display and graphics support, a separate healthy launch must acknowledge its first frame with the same workspace, followed by another readback. Linux uses Xvfb. A Mac without Metal or a noninteractive Windows session reports missing display coverage explicitly. The release workflow checks the commit, native archive digest, rollback, workspace readback and first-frame result before signing.

The [upstream qualification](../../scripts/rustman/qualify-updater-core.sh) uses the unmodified `gpui-updater-core 0.5.4` package. Its directory delta API successfully reconstructed files, but its unconditional `ureq/rustls` feature selects `ring` with the desktop's locked rustls version. The desktop dependency gate forbids that provider. Rustman uses the existing provider with reqwest, ed25519-dalek for release verification and the published bsdiff crate for binary patches. The qualification probe is separate from the product dependency graph.
