#!/usr/bin/env bash
set -euo pipefail

case "${1:-}" in
    ""|--open) ;;
    *) echo "Usage: $0 [--open]" >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || { echo "Usage: $0 [--open]" >&2; exit 2; }
case "${RUSTMAN_DEV_WINDOW_SIZE:-}" in
    ""|1120x720|1440x900) ;;
    *) echo "RUSTMAN_DEV_WINDOW_SIZE must be 1120x720 or 1440x900" >&2; exit 2 ;;
esac

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
[[ "$(uname -s)" == "Darwin" ]] || { echo "Native launcher requires macOS" >&2; exit 1; }

desktop="$rustman_desktop_target/debug/rustman"
# Only the owned acceptance instance must stop. Cargo replaces the executable;
# a separately running user's process keeps its loaded image and is never killed.
python3 "$root/scripts/rustman/check-dev-native-stopped.py" "$RUSTMAN_ACCEPTANCE_ROOT" "$desktop"

# Build all runtime helpers with the same profile and target as ordinary cargo run.
cargo build --locked --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged
cargo build --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd
cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-sim -p rustman-runner -p rustman-script --bins
cargo build --locked --bin rustman
[[ "$("$desktop" --build-identity)" == "desktop" ]] || { echo "Expected the normal development binary" >&2; exit 1; }

python3 - "$RUSTMAN_ACCEPTANCE_ROOT" "$desktop" "$TMPDIR" <<'PY'
import hashlib
import json
import os
import pathlib
import plistlib
import sys

root, desktop, temporary = map(pathlib.Path, sys.argv[1:])
window_size = os.environ.get("RUSTMAN_DEV_WINDOW_SIZE") or ("1120x720" if os.environ.get("RUSTMAN_DEV_MINIMUM_WINDOW") == "1" else "1200x800")
root = root.resolve() / "dev-native"
workspace = pathlib.Path(os.environ.get("RUSTMAN_ACCEPTANCE_WORKSPACE", str(root / "workspace"))).resolve()
marker = workspace / ".rustman-dev-native"
if workspace.exists() and not marker.exists() and any(workspace.iterdir()):
    raise SystemExit("Refusing to reuse unmarked nonempty development data")
workspace.mkdir(parents=True, exist_ok=True)
marker.write_text("Disposable isolated native development workspace\n")
logs = root / "logs"
logs.mkdir(parents=True, exist_ok=True)
app = root / "Rustman Development.app"
contents = app / "Contents"
macos = contents / "MacOS"
macos.mkdir(parents=True, exist_ok=True)
launcher = macos / "RustmanDevelopment"
# The app references the shared binary; no executable is copied or rebuilt here.
if launcher.exists() or launcher.is_symlink():
    launcher.unlink()
launcher.symlink_to(desktop)
background = os.environ.get("RUSTMAN_DEV_BACKGROUND") == "1"
with (contents / "Info.plist").open("wb") as stream:
    plistlib.dump({
        "CFBundleExecutable": "RustmanDevelopment",
        "CFBundleIdentifier": "io.rustman.development.isolated",
        "CFBundleName": "Rustman Development",
        "CFBundleDisplayName": "Rustman Development",
        "CFBundlePackageType": "APPL",
        "CFBundleVersion": "1",
        "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication",
        "LSUIElement": background,
        "LSEnvironment": {
            "RUSTMAN_DEV_NATIVE": "1",
            "RUSTMAN_DEV_BACKGROUND": "1" if background else "0",
            "RUSTMAN_DEV_NATIVE_BUNDLE": str(app),
            "RUSTMAN_DEV_MINIMUM_WINDOW": "1" if os.environ.get("RUSTMAN_DEV_MINIMUM_WINDOW") == "1" else "0",
            "RUSTMAN_DEV_WINDOW_SIZE": os.environ.get("RUSTMAN_DEV_WINDOW_SIZE", ""),
            "RUSTMAN_GUI_STORAGE_DIR": str(workspace),
            "RUSTMAN_LOG_DIR": str(logs),
            "TMPDIR": str(temporary),
            "RUSTMAN_WINDOW_DIAGNOSTICS": "1" if os.environ.get("RUSTMAN_WINDOW_DIAGNOSTICS") == "1" else "0",
            "RUSTMAN_INPUT_DIAGNOSTICS": "1" if os.environ.get("RUSTMAN_INPUT_DIAGNOSTICS") == "1" else "0",
        },
    }, stream)
digest = hashlib.sha256()
with desktop.open("rb") as stream:
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(chunk)
(root / "build-identity.json").write_text(json.dumps({
    "executable": str(desktop),
    "sha256": digest.hexdigest(),
    "workspace": str(workspace),
    "profile": "dev",
    "features": "default",
    "background": background,
    "minimum_window": window_size == "1120x720",
    "window_size": window_size,
}, indent=2) + "\n")
print(app)
print(f"Shared executable: {desktop}")
print(f"Isolated workspace: {workspace}")
PY

if [[ "${1:-}" == "--open" ]]; then
    bash "$root/scripts/rustman/reopen-dev-native.sh"
fi
