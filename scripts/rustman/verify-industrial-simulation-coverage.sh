#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
export CARGO_NET_OFFLINE=true
python3 scripts/rustman/check-simulator-boundaries.py
python3 scripts/rustman/dependency_contracts.py
bash rustman-iot/scripts/check-pure-rust.sh
bash scripts/rustman/verify-industrial-point-authoring.sh
cargo test --locked --manifest-path rustman-iot/Cargo.toml \
    -p rustman-protocol-bacnet -p rustman-protocol-dlt645 --test '*'
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --test plc_simulation
cargo clippy --locked --manifest-path rustman-iot/Cargo.toml \
    -p rustman-protocol-fins -p rustman-protocol-mc -p rustman-protocol-bacnet -p rustman-protocol-dlt645 \
    --all-targets -- -D warnings
export RUSTMAN_SOCAT="${RUSTMAN_SOCAT:-$(command -v socat)}"
export RUSTMAN_SERIAL_FIXTURE_ROOT="$RUSTMAN_ACCEPTANCE_ROOT/simulation-coverage-serial-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$RUSTMAN_SERIAL_FIXTURE_ROOT"
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-protocol-dlt645 \
    --test simulator socat_energy_simulation_controls_readback_and_release -- --ignored --test-threads=1
printf 'Industrial simulation coverage gates passed. Native clicks require separate acceptance.\n'
