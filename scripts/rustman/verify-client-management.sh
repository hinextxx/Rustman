#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source scripts/rustman/paths.sh
export CARGO_NET_OFFLINE=true
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iot-application --test loopback -q
bash scripts/rustman/verify-independent-workflows.sh
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --test external_read
python3 scripts/rustman/external-peer-fixture.py \
    --artifact-dir "$RUSTMAN_ACCEPTANCE_ROOT/client-management-fixture"

# The caller provisions a loopback peer and records its implementation/version.
# A successful run does not identify whether that peer uses a different stack.
for protocol in MODBUS OPCUA; do
    variable="RUSTMAN_EXTERNAL_${protocol}_ADDR"
    if [[ -n "${!variable:-}" ]]; then
        name="$(printf '%s' "$protocol" | tr '[:upper:]' '[:lower:]')"
        cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd \
            --test external_read "external_${name}_read_only" -- --ignored --nocapture
    else
        printf '%s peer not configured; external read skipped.\n' "$protocol"
    fi
done
printf 'Client management regression gates passed; native evidence is separate.\n'
