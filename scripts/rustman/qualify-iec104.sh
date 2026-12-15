#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
if [[ "$#" -ne 0 ]]; then
    printf 'Usage: %s\n' "$0" >&2
    exit 2
fi
manifest="$root/rustman-iot/qualification/iec104/Cargo.toml"
metadata="$RUSTMAN_LOG_DIR/iec104-unmodified-metadata.json"
cargo metadata --manifest-path "$manifest" --locked --format-version 1 > "$metadata"
python3 - "$metadata" <<'PY'
import hashlib
import json
from pathlib import Path
import sys
import tarfile

metadata = json.loads(Path(sys.argv[1]).read_text())
packages = [p for p in metadata["packages"] if p["name"] == "iec104"]
if len(packages) != 1:
    raise SystemExit("Expected exactly one IEC 104 registry dependency")
package = packages[0]
if package["version"] != "0.5.1" or not (package["source"] or "").startswith("registry+"):
    raise SystemExit("IEC 104 must be the reviewed unmodified registry release")
node = next(n for n in metadata["resolve"]["nodes"] if n["id"] == package["id"])
if node["features"]:
    raise SystemExit("Unreviewed IEC 104 features: " + str(node["features"]))
directory = Path(package["manifest_path"]).parent
archive = directory.parents[2] / "cache" / directory.parent.name / "iec104-0.5.1.crate"
if hashlib.sha256(archive.read_bytes()).hexdigest() != "94b113da374e672e17c4632bceebe9fd857053a5eff46c0de23b6055f1cdc5c3":
    raise SystemExit("Unreviewed IEC 104 archive checksum")
expected_files = set()
with tarfile.open(archive, "r:gz") as source:
    for member in source.getmembers():
        if not member.isfile():
            continue
        relative = Path(member.name).relative_to("iec104-0.5.1")
        expected_files.add(relative.as_posix())
        if (directory / relative).read_bytes() != source.extractfile(member).read():
            raise SystemExit("Modified third-party file: " + str(relative))
actual_files = {p.relative_to(directory).as_posix() for p in directory.rglob("*") if p.is_file()}
if actual_files - expected_files - {".cargo-ok"}:
    raise SystemExit("Unexpected third-party source files: " + str(actual_files - expected_files - {".cargo-ok"}))
print("Verified unmodified iec104 0.5.1 source, manifest and disabled optional features.")
PY
bash "$root/rustman-iot/scripts/check-pure-rust.sh" "$manifest" \
    2>&1 | tee "$RUSTMAN_LOG_DIR/iec104-unmodified-pure-rust.log"
cargo tree --manifest-path "$manifest" --locked --edges normal,build --target all \
    > "$RUSTMAN_LOG_DIR/iec104-unmodified-dependency-tree.txt"
if cargo test --manifest-path "$manifest" --locked --test link \
    2>&1 | tee "$RUSTMAN_LOG_DIR/iec104-upstream-extended.log"; then
    printf 'Local IEC 104 probes passed; independent station and integration acceptance remain separate gates.\n'
else
    printf 'IEC 104 extended profile is NOT QUALIFIED; inspect the failure log. Basic-profile integration has separate restricted-workflow tests.\n' >&2
    exit 1
fi
