# Development setup

Use the project toolchain from the repository root. The desktop and the core,
storage and industrial workspaces share the same Cargo target when launched
through the development scripts.

## Local paths

Cargo reads optional workstation settings from `.cargo/local.toml`. This file
is ignored by Git. To keep build products on a separate volume, set
`build.target-dir` there to an absolute directory, or set `CARGO_TARGET_DIR`
in the shell before running the scripts.

```sh
source scripts/rustman/paths.sh
```

The helper derives `RUSTMAN_WORK_DIR` from the parent of the target directory.
It uses separate directories for temporary files, logs, application data,
acceptance workspaces and packages. Keep runtime data outside the Cargo
target so that cleaning build artifacts cannot delete a workspace.
Source the helper before running individual probes or examples that use these paths.

## Run the desktop

```sh
scripts/rustman/run-dev.sh
```

The launcher builds the default development binary and locates the storage,
industrial, network simulation and script workers. To use disposable data on
macOS, quit any existing isolated instance and run the native launcher.

```sh
bash scripts/rustman/prepare-dev-native.sh --open
```

The launcher marks the isolated workspace and checks the executable identity.
The standalone Runner uses explicit storage and input paths.

On macOS, run `bash scripts/rustman/verify-background-native.sh` to exercise
a hidden development window without focusing it. This creates a new disposable
workspace, verifies the shared executable on every launch and uses only the
app's own window handle. Three launches receive finite loopback WebSocket
and TCP streams while editing a draft and changing views. The exercise checks
the frame sequence and owning request. A fourth launch checks the saved state.
The reported edit times include layout, with no physical input or display
latency. This exercise does not operate other applications or the clipboard.

To measure longer sessions, source `scripts/rustman/paths.sh` in Bash, then run
`python3 scripts/rustman/verify-sustained.py` with the cached Redis and NATS
peers from the existing qualification scripts. The default runs three ten-minute
cycles with idle intervals, peer restarts and draft readback. Use `--quick`
for a smoke check or `--stress` for a one-minute run at a shorter interval.
The report measures the headless adapter process and storage operations.
WebSocket and MQTT use local simulators. These runs do not qualify devices.

## Verify a checkout

Fetch the locked dependencies and the published sources used for dependency
audits before running the offline development checks.

```sh
bash scripts/rustman/verify-quality.sh fetch
bash scripts/rustman/verify-dev.sh checks
bash scripts/rustman/verify-dev.sh all
```

The checks cover the desktop binary, Clippy, dependency contracts and Rust
implementation boundaries. The full development command also runs the selected
network integration targets. External devices and interactive desktop behavior
require separate verification.
