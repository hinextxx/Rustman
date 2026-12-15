#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
export CARGO_NET_OFFLINE=true
export RUSTMAN_SOCAT="${RUSTMAN_SOCAT:-$(command -v socat)}"
test -x "$RUSTMAN_SOCAT"
export RUSTMAN_SERIAL_FIXTURE_ROOT="$RUSTMAN_ACCEPTANCE_ROOT/point-authoring-serial-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$RUSTMAN_SERIAL_FIXTURE_ROOT"

cargo check --locked -q --features acceptance
cargo clippy --locked --all-targets --features acceptance -- -D warnings
cargo test --locked --manifest-path rustman-iot/Cargo.toml \
    -p rustman-iot-application -p rustman-protocol-modbus \
    -p rustman-protocol-opcua -p rustman-protocol-iec104 --test '*'
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd \
    --test point_authoring --test simulation_boundary
cargo clippy --locked --manifest-path rustman-iot/Cargo.toml \
    -p rustman-iot-api -p rustman-iot-application -p rustman-iot-simulator \
    -p rustman-protocol-modbus -p rustman-protocol-opcua -p rustman-protocol-iec104 \
    -p rustman-iotd --all-targets -- -D warnings
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-modbus \
    --test socat rtu_socat_simulation_pause_reset_unit_isolation_and_release \
    -- --ignored --test-threads=1
printf 'Industrial point authoring gates passed. Serial fixtures: %s\n' "$RUSTMAN_SERIAL_FIXTURE_ROOT"
