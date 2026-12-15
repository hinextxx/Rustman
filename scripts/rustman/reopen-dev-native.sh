#!/usr/bin/env bash
# Reopen the verified shared build without inheriting normal-workspace settings.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
[[ $# -eq 0 && "$(uname -s)" == Darwin ]] || { echo "Usage (macOS): $0" >&2; exit 2; }
python3 "$root/scripts/rustman/check-dev-native-stopped.py" "$RUSTMAN_ACCEPTANCE_ROOT" "$CARGO_TARGET_DIR/debug/rustman"
python3 - "$RUSTMAN_ACCEPTANCE_ROOT" "$CARGO_TARGET_DIR/debug/rustman" <<'PY'
import hashlib
import json
from pathlib import Path
import plistlib
import subprocess
import sys

root, desktop = map(Path, sys.argv[1:])
bundle = root / "dev-native/Rustman Development.app"
identity = json.loads((root / "dev-native/build-identity.json").read_text())
if identity["profile"] != "dev" or identity["features"] != "default":
    raise SystemExit("Prepare the current default development build first")
digest = hashlib.sha256()
with desktop.open("rb") as stream:
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(chunk)
if digest.hexdigest() != identity["sha256"]:
    raise SystemExit("Build identity changed; run prepare-dev-native.sh first")
if (bundle / "Contents/MacOS/RustmanDevelopment").resolve() != desktop.resolve():
    raise SystemExit("Development executable is not the shared build")
values = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())["LSEnvironment"]
workspace = Path(values["RUSTMAN_GUI_STORAGE_DIR"]).resolve()
if root.resolve() not in workspace.parents or not (workspace / ".rustman-dev-native").is_file():
    raise SystemExit("Development workspace isolation is missing")
command = ["open", "-n", str(bundle)]
for key, value in values.items():
    command.extend(["--env", f"{key}={value}"])
subprocess.run(command, check=True)
print(f"Reopened verified default-dev build in {workspace}")
PY
