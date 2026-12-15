#!/usr/bin/env bash
# Default-dev process/integration evidence only; no unit suites or Runner execution.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
export CARGO_NET_OFFLINE=true
export RUSTMAN_SOCAT="${RUSTMAN_SOCAT:-$(command -v socat)}"
test -x "$RUSTMAN_SOCAT"
mkdir -p "$RUSTMAN_ACCEPTANCE_ROOT/client-service-productivity-evidence"
export RUSTMAN_SERIAL_FIXTURE_ROOT
RUSTMAN_SERIAL_FIXTURE_ROOT="$(mktemp -d "$RUSTMAN_ACCEPTANCE_ROOT/productivity-serial-XXXXXX")"
log="$RUSTMAN_LOG_DIR/client-service-productivity.log"
exec 3>&1
trap 'status=$?; if [[ $status -ne 0 ]]; then tail -n 100 "$log" >&3; fi' EXIT
{
    bash scripts/rustman/verify-dev.sh all
    bash scripts/rustman/verify-table-authoring-parity.sh
    cargo build --locked --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged
    cargo build --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd
    export RUSTMAN_IOTD_PATH="$CARGO_TARGET_DIR/debug/rustman-iotd"
    for example in scoped_save_recovery selective_exchange; do
        cargo run --locked --manifest-path rustman-core/Cargo.toml \
            -p rustman-infrastructure --example "$example" -- \
            "$CARGO_TARGET_DIR/debug/rustman-storaged" \
            "$RUSTMAN_ACCEPTANCE_ROOT/client-service-productivity-evidence"
    done
    for example in variable_context response_comparison; do
        cargo run --locked --manifest-path rustman-core/Cargo.toml \
            -p rustman-application --example "$example"
    done
    for example in http_presets http_conditions http_sequences; do
        cargo run --locked --manifest-path rustman-core/Cargo.toml \
            -p rustman-simulator --example "$example"
    done
    cargo run --locked --manifest-path rustman-iot/Cargo.toml \
        -p rustman-iotd --example engineering_write
    # The normal host dependency enables the desktop's protocol capabilities.
    # Select only this integration target; no host/Runner tests are executed.
    cargo test --locked --manifest-path rustman-core/Cargo.toml \
        -p rustman-network -p rustman-runner-host --test serial -- \
        --include-ignored --test-threads=1
} > "$log" 2>&1
printf 'Client/service process gates passed: %s\n' "$log"
printf 'Native interaction and same-profile performance measurement are separate.\n'
