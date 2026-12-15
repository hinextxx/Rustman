#!/usr/bin/env bash
# Default-dev integration journeys only; no unit suites or alternate targets/features.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source scripts/rustman/paths.sh
export CARGO_NET_OFFLINE=true
log="$RUSTMAN_LOG_DIR/practical-final-workflows.log"
: > "$log"

run() {
    printf '\nRUN %s\n' "$*" | tee -a "$log"
    if ! "$@" >> "$log" 2>&1; then
        tail -70 "$log" >&2
        return 1
    fi
    printf 'PASS %s\n' "$*" | tee -a "$log"
}

run cargo build --locked --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged
run cargo build --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd
run cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-sim -p rustman-script --bins
run cargo clippy --locked --bin rustman -- -D warnings

for example in multipart_workflow http_defaults_workflow response_variable_workflow \
    http_binary_workflow schema_authoring_workflow captured_payload_workflow \
    frozen_traffic_workflow industrial_snapshots_workflow rtu_batch_workflow plc_batch_workflow; do
    run cargo run --locked --example "$example"
done
run cargo run --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-opcua --example compound_inspection
for example in live_events unary_service stream_feedback; do
    run cargo run --locked --manifest-path rustman-core/Cargo.toml -p rustman-simulator --example "$example"
done
printf '\nProcess verification complete. Native acceptance is separate, never inferred.\n' | tee -a "$log"
