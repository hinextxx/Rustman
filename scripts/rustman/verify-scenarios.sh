#!/usr/bin/env bash
# Current-default-dev process acceptance; no unit suite or feature overrides.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source scripts/rustman/paths.sh
export CARGO_NET_OFFLINE=true
export RUSTMAN_IOTD_PATH="$CARGO_TARGET_DIR/debug/rustman-iotd"
export RUSTMAN_SIM_WORKER="$CARGO_TARGET_DIR/debug/rustman-sim"
export RUSTMAN_SCRIPT_WORKER="$CARGO_TARGET_DIR/debug/rustman-script-worker"
export RUSTMAN_SOCAT="$(command -v socat)"
export RUSTMAN_SERIAL_FIXTURE_ROOT="$RUSTMAN_ACCEPTANCE_ROOT/consolidation-serial"
evidence="$(mktemp -d "$RUSTMAN_ACCEPTANCE_ROOT/scenario-regression-XXXXXX")"
trap 'status=$?; if [[ $status -ne 0 ]]; then printf "Failed; evidence: %s\n" "$evidence"; fi' EXIT
cargo build --locked --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged > "$evidence/build.log" 2>&1
cargo build --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd >> "$evidence/build.log" 2>&1
cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-sim -p rustman-script -p rustman-runner --bins --examples >> "$evidence/build.log" 2>&1
cargo build --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-opcua --example secure_scenario_fixture >> "$evidence/build.log" 2>&1
cargo build --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --example engineering_write >> "$evidence/build.log" 2>&1
"$CARGO_TARGET_DIR/debug/examples/engineering_write" > "$evidence/engineering-write.log" 2>&1
cargo build --locked --manifest-path rustman-core/Cargo.toml -p rustman-simulator --example http_conditions --example http_sequences >> "$evidence/build.log" 2>&1
"$CARGO_TARGET_DIR/debug/examples/http_conditions" > "$evidence/http-conditions.log" 2>&1
"$CARGO_TARGET_DIR/debug/examples/http_sequences" > "$evidence/http-sequences.log" 2>&1
git rev-parse HEAD > "$evidence/source.txt"
git diff --stat >> "$evidence/source.txt"
"$CARGO_TARGET_DIR/debug/examples/diagnostic_export" > "$evidence/diagnostic-export.log" 2>&1
for scenario in foundation business_rules http_services listener_lifecycle mqtt_commands sse_completion \
    socketio finite_streams modbus rtu opcua secure_opcua telemetry coap raw inputs writes plc portable dataset; do
    "$CARGO_TARGET_DIR/debug/examples/scenario_$scenario" > "$evidence/$scenario.log" 2>&1
    printf 'PASS %s\n' "$scenario" | tee -a "$evidence/results.txt"
done
# Repeat cancellation and scope cleanup with fresh per-example databases.
for scenario in listener_lifecycle raw writes; do
    "$CARGO_TARGET_DIR/debug/examples/scenario_$scenario" > "$evidence/repeat-$scenario.log" 2>&1
    printf 'PASS repeat-%s\n' "$scenario" | tee -a "$evidence/results.txt"
done
printf 'Scenario process acceptance passed: %s\n' "$evidence"
