#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
export CARGO_NET_OFFLINE=true
bash scripts/rustman/verify-industrial-simulation-coverage.sh
cargo test --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iotd --test service_client_points -- --nocapture
bash scripts/rustman/verify-quality.sh boundaries
printf 'Industrial simulation usability gates passed. Native acceptance is separate.\n'
