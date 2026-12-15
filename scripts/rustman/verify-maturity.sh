#!/usr/bin/env bash
# Default-dev process regression; no unit suites, alternate targets or features.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source scripts/rustman/paths.sh
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1
log="$RUSTMAN_LOG_DIR/maturity-regression.log"
exec 3>&1
trap 'status=$?; if [[ $status -ne 0 ]]; then tail -n 80 "$log" >&3; fi' EXIT
{
    bash scripts/rustman/verify-dev.sh checks
    cargo clippy --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iot-application --lib -- -D warnings
    cargo build --locked --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged
    cargo build --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd
    cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-sim --bin rustman-sim
    export RUSTMAN_SIM_WORKER="$CARGO_TARGET_DIR/debug/rustman-sim"
    examples=(multipart_workflow operation_examples_workflow frozen_traffic_workflow
        mqtt_topics_workflow tcp_tls_workflow industrial_snapshots_workflow
        industrial_batch_write_workflow)
    args=()
    for example in "${examples[@]}"; do args+=(--example "$example"); done
    cargo clippy --locked --bin rustman "${args[@]}" -- -D warnings
    for example in "${examples[@]}"; do
        echo "=== $example ==="
        cargo run --locked --example "$example"
    done
} > "$log" 2>&1
printf 'Maturity static/process regression passed: %s\n' "$log"
printf 'Native clicks, external peers and unexercised transports require separate evidence.\n'
