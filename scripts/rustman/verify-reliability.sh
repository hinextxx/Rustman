#!/usr/bin/env bash
# Shared default-dev process workflows; no unit suite or alternate build graph.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source scripts/rustman/paths.sh
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1
# Headless examples do not relink the desktop. Native rebuild/launch keeps its
# separate stopped-owner gate; verify the shared desktop image stays unchanged.
desktop_identity() {
    python3 - "$CARGO_TARGET_DIR/debug/rustman" <<'PY'
import hashlib
from pathlib import Path
import sys
path = Path(sys.argv[1])
if not path.is_file():
    print("absent")
else:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    print(digest.hexdigest())
PY
}
before="$(desktop_identity)"
log="$RUSTMAN_LOG_DIR/reliability-process.log"
exec 3>&1
trap 'status=$?; if [[ $status -ne 0 ]]; then tail -n 80 "$log" >&3; fi' EXIT
{
    for example in http_sequences socket_failures streaming_service stream_feedback graphql_outcomes; do
        cargo clippy --locked --manifest-path rustman-core/Cargo.toml -p rustman-simulator --example "$example" -- -D warnings
        cargo run --locked --manifest-path rustman-core/Cargo.toml -p rustman-simulator --example "$example"
    done
    cargo build --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd
    cargo run --locked --example plc_batch_workflow
    cargo clippy --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-opcua --example compound_inspection -- -D warnings
    cargo run --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-opcua --example compound_inspection
} > "$log" 2>&1
[[ "$(desktop_identity)" == "$before" ]] || { echo "Headless verification replaced the desktop image" >&2; exit 1; }
printf 'Reliability process workflows passed: %s\n' "$log"
printf 'Current-code native inspection and cleanup are separate gates.\n'
