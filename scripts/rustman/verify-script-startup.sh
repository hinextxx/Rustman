#!/usr/bin/env bash
# Default-dev script measurements and explicit real-process integration only.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1
mkdir -p "$RUSTMAN_ACCEPTANCE_ROOT"
evidence="$(mktemp -d "$RUSTMAN_ACCEPTANCE_ROOT/script-startup-XXXXXX")"
log="$evidence/verification.log"
exec 3>&1
trap 'status=$?; if [[ $status -ne 0 ]]; then tail -n 80 "$log" >&3; fi' EXIT
{
    cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-script --bin rustman-script-worker
    cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-infrastructure --example worker_probe
    cargo build --locked --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged
    cargo build --locked --example http_lifecycle_workflow
    # Keep this additional lint gate on the diagnostic example. The unchanged
    # desktop verify-dev.sh checks gate owns the product's strict/static baseline.
    cargo clippy --locked --no-deps --manifest-path rustman-core/Cargo.toml -p rustman-infrastructure --example worker_probe -- -D warnings
    cargo clippy --locked --example http_lifecycle_workflow -- -D warnings
    cargo test --locked --manifest-path rustman-core/Cargo.toml -p rustman-script \
        --test process_worker -- --test-threads=1
    # Restore the ordinary worker after integration-target feature unification,
    # then take measurements and hashes without any intervening build.
    cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-script --bin rustman-script-worker
    for workload in pre-comments post-noop; do
        "$CARGO_TARGET_DIR/debug/examples/worker_probe" \
            "$CARGO_TARGET_DIR/debug/rustman-script-worker" 100 "$workload" > "$evidence/$workload.jsonl"
    done
    "$CARGO_TARGET_DIR/debug/examples/http_lifecycle_workflow"
    python3 - "$evidence" "$CARGO_TARGET_DIR/debug/rustman-script-worker" <<'PY'
import hashlib
import json
import math
import platform
from pathlib import Path
import subprocess
import sys

root, worker = map(Path, sys.argv[1:])
summary = {"profile": "dev", "features": "default",
           "source_head": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
           "tracked_diff_sha256": hashlib.sha256(subprocess.check_output(["git", "diff", "HEAD"])).hexdigest(),
           "compiler": subprocess.check_output(["rustc", "--version"], text=True).strip(),
           "host": platform.platform(),
           "worker_sha256": hashlib.sha256(worker.read_bytes()).hexdigest(),
           "probe_sha256": hashlib.sha256((worker.parent / "examples/worker_probe").read_bytes()).hexdigest(),
           "scope": "First-in-probe and repeated process starts; not OS-cache-flushed cold starts",
           "workloads": {}}
for name in ("pre-comments", "post-noop"):
    rows = [json.loads(line) for line in (root / (name + ".jsonl")).read_text().splitlines()]
    if len(rows) != 100 or any(row["error"] is not None for row in rows):
        raise SystemExit("Incomplete or failed worker measurements")
    timings = {}
    for key in ("ready_ms", "input_sent_ms", "output_received_ms", "completed_ms"):
        values = sorted(row[key] for row in rows[1:])
        timings[key] = {"p50": values[math.ceil(len(values) * .5) - 1],
                        "p95": values[math.ceil(len(values) * .95) - 1]}
    summary["workloads"][name] = {"count": len(rows), "first": rows[0], "repeated": timings}
(root / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
PY
} > "$log" 2>&1
printf 'Script startup and lifecycle gate passed: %s\n' "$evidence"
printf 'Native stage feedback and inactive restart require separate acceptance.\n'
