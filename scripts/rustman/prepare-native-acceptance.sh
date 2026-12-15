#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
if [[ "$(uname -s)" != "Darwin" ]]; then
    printf 'Native acceptance packaging currently requires macOS.\n' >&2
    exit 1
fi
mkdir -p "$rustman_acceptance_root"
evidence="$(mktemp -d "$rustman_acceptance_root/native-beta-XXXXXX")"
cargo run --manifest-path rustman-core/Cargo.toml --locked \
    -p rustman-application --example native_acceptance_data -- "$evidence/data"
RUSTMAN_ACCEPTANCE=1 RUSTMAN_PACKAGE_DIR="$evidence/package" \
    RUSTMAN_ACCEPTANCE_WORKSPACE="$evidence/workspace" \
    "$root/scripts/rustman/package-macos.sh"
python3 - "$root" "$evidence" <<'PY'
import datetime
import hashlib
import json
import pathlib
import platform
import subprocess
import sys

root, evidence = map(pathlib.Path, sys.argv[1:])
contents = evidence / "package/Rustman.app/Contents"
files = [contents / "MacOS/RustmanAcceptance"]
files += [p for p in (contents / "Resources").iterdir() if p.name.startswith("rustman-")]
files += list((evidence / "data").glob("*.json"))
manifest = {
    "recorded_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
    "source_commit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip(),
    "tracked_diff_sha256": hashlib.sha256(subprocess.check_output(["git", "diff", "HEAD", "--binary"], cwd=root)).hexdigest(),
    "machine": platform.platform(),
    "compiler": subprocess.check_output(["rustc", "--version"], text=True).strip(),
    "xcode": subprocess.check_output(["xcodebuild", "-version"], text=True).strip(),
    "sdk_version": subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-version"], text=True).strip(),
    "acceptance": json.loads((contents / "Resources/acceptance.json").read_text()),
    "files": {str(p.relative_to(evidence)): hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(files)},
    "required_matrix": {"viewports": [[1120, 720], [1152, 768], [1440, 900]], "themes": ["dark", "light"]},
    "native_results": [],
}
(evidence / "build-identity.json").write_text(json.dumps(manifest, indent=2) + "\n")
PY
printf 'Acceptance evidence: %s\n' "$evidence"
printf 'Open only: %s/package/Rustman.app\n' "$evidence"
printf 'Native results are intentionally empty until target-app interactions are observed.\n'
