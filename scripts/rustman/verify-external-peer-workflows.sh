#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source scripts/rustman/paths.sh
export CARGO_NET_OFFLINE=true
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iot-application --test loopback -q
bash scripts/rustman/verify-independent-workflows.sh
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --test process_boundary
python3 scripts/rustman/external-peer-fixture.py \
    --artifact-dir "$RUSTMAN_ACCEPTANCE_ROOT/external-peer-fixture"
printf 'External workflow regression gates passed; independent/native evidence is separate.\n'
