#!/usr/bin/env bash
# Default dev target only; existing integration cases, never a unit-suite runner.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
export CARGO_NET_OFFLINE=true
export RUSTMAN_SOCAT="${RUSTMAN_SOCAT:-$(command -v socat)}"
test -x "$RUSTMAN_SOCAT"
export RUSTMAN_SERIAL_FIXTURE_ROOT="$RUSTMAN_ACCEPTANCE_ROOT/table-authoring-parity/serial"
mkdir -p "$RUSTMAN_SERIAL_FIXTURE_ROOT"
log="$RUSTMAN_LOG_DIR/table-authoring-parity.log"
exec 3>&1
trap 'status=$?; if [[ $status -ne 0 ]]; then tail -n 80 "$log" >&3; fi' EXIT
{
    cargo check --locked --bin rustman
    cargo clippy --locked --bin rustman -- -D warnings
    cargo clippy --locked --manifest-path rustman-iot/Cargo.toml \
        -p rustman-iot-application --lib -- -D warnings
    python3 scripts/rustman/check-simulator-boundaries.py --frozen-only
    python3 scripts/rustman/dependency_contracts.py
    cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd \
        --test service_client_points --test monitoring_boundary --test iec104_boundary \
        --test dlt645_boundary --test plc_simulation --test serial_process \
        --test simulation_boundary -- \
        --include-ignored --test-threads=1 --skip service_points::tests::
    cargo test --locked --manifest-path rustman-iot/Cargo.toml \
        -p rustman-protocol-bacnet --test workflows \
        bacnet_discovers_browses_mixed_properties_and_command_priorities -- \
        --exact --test-threads=1
} > "$log" 2>&1
printf 'Table authoring integration gates passed: %s\n' "$log"
printf 'Run the native application separately to check table editing.\n'
