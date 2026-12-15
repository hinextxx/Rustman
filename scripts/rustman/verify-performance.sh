#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
if [[ $# -gt 1 ]]; then printf 'Usage: %s [baseline.json]\n' "$0" >&2; exit 2; fi
mkdir -p "$rustman_acceptance_root"
evidence="$(mktemp -d "$rustman_acceptance_root/performance-XXXXXX")"
cargo build --locked --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged > "$evidence/build.log" 2>&1
# Compile everything first, then measure the same default-dev binaries sequentially.
cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-runner \
    --example dev_responsiveness >> "$evidence/build.log" 2>&1
RUSTMAN_PERF_EVIDENCE="$evidence" "$CARGO_TARGET_DIR/debug/examples/dev_responsiveness" \
    > "$evidence/storage.log" 2>&1
if [[ $# -eq 1 ]]; then set -- --baseline "$1"; fi
python3 scripts/rustman/performance_report.py --output "$evidence/baseline.json" \
    --profile dev --executable "$CARGO_TARGET_DIR/debug/examples/dev_responsiveness" \
    --executable "$CARGO_TARGET_DIR/debug/rustman-storaged" "$@" "$evidence/storage.log"
printf 'Performance evidence: %s\n' "$evidence"
