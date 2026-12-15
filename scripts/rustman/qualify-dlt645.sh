#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
if [[ "$#" -ne 0 ]]; then
    printf 'Usage: %s\n' "$0" >&2
    exit 2
fi
manifest="$root/rustman-iot/qualification/dlt645/Cargo.toml"
metadata="$RUSTMAN_LOG_DIR/dlt645-qualification-metadata.json"
cargo metadata --manifest-path "$manifest" --locked --format-version 1 > "$metadata"
production="$RUSTMAN_LOG_DIR/dlt645-production-metadata.json"
cargo metadata --manifest-path "$root/rustman-iot/Cargo.toml" --locked --format-version 1 > "$production"
python3 - "$metadata" "$production" <<'PY'
import json
from pathlib import Path
import subprocess
import sys

expected = {
    "dlt645-2007": ("8d67b7d3671ee46ccbfcc8b2c9221bf85bb409b7", "protocol-parser.git"),
    "proto-common": ("8d67b7d3671ee46ccbfcc8b2c9221bf85bb409b7", "protocol-parser.git"),
    "spec-engine": ("60b5798fe115182841f90a6b6346100edf3b511e", "spec-engine"),
    "spec-compiler": ("60b5798fe115182841f90a6b6346100edf3b511e", "spec-engine"),
}
for metadata_path in sys.argv[1:]:
    metadata = json.loads(Path(metadata_path).read_text())
    seen = set()
    for package in metadata["packages"]:
        if package["name"] not in expected:
            continue
        name = package["name"]
        revision, repository = expected[name]
        source = package["source"] or ""
        if not source.startswith("git+https://github.com/zerojacks/" + repository) or not source.endswith("#" + revision):
            raise SystemExit("Unreviewed source identity: " + name)
        if package["license"] != "MIT":
            raise SystemExit("Unreviewed license declaration: " + name)
        directory = Path(package["manifest_path"]).parent
        def git(*args):
            return subprocess.check_output(["git", "-C", str(directory), *args], text=True).strip()
        if git("rev-parse", "HEAD") != revision or git("diff", "HEAD", "--"):
            raise SystemExit("Modified upstream checkout: " + name)
        extra = git("ls-files", "--others", "--exclude-standard").splitlines()
        if any(path != ".cargo-ok" for path in extra):
            raise SystemExit("Unexpected upstream files: " + name)
        seen.add(name)
    if seen != expected.keys():
        raise SystemExit("Missing expected dependency: " + str(expected.keys() - seen))
print("Verified unchanged pinned DL/T 645 and dictionary dependencies; MIT declarations.")
PY
bash "$root/rustman-iot/scripts/check-pure-rust.sh" "$manifest"
cargo fmt --manifest-path "$manifest" -- --check
cargo test --manifest-path "$manifest" --locked --test wire
cargo clippy --manifest-path "$manifest" --all-targets --locked -- -D warnings
printf 'DL/T 645 frame qualification passed; transport/product acceptance is separate.\n'
