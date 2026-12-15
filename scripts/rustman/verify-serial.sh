#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
export RUSTMAN_SOCAT="${RUSTMAN_SOCAT:-$(command -v socat)}"
test -x "$RUSTMAN_SOCAT"
export RUSTMAN_SERIAL_FIXTURE_ROOT="$RUSTMAN_ACCEPTANCE_ROOT/serial-socat-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$RUSTMAN_SERIAL_FIXTURE_ROOT"
cargo test --manifest-path rustman-core/Cargo.toml -p rustman-network --features serial --locked --test serial -- --include-ignored --test-threads=1
cargo test --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-modbus --locked --test socat -- --ignored --test-threads=1
cargo test --manifest-path rustman-iot/Cargo.toml -p rustman-iot-application --locked --test loopback point_lists_modbus_rtu_socat -- --ignored --test-threads=1
cargo test --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --locked --test serial_process -- --ignored --test-threads=1
cargo test --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-dlt645 --locked --test '*' socat -- --ignored --test-threads=1
cargo test --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --locked --test dlt645_boundary -- --ignored --test-threads=1
printf 'Socat serial acceptance passed: %s\n' "$RUSTMAN_SERIAL_FIXTURE_ROOT"
