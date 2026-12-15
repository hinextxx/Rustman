#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source scripts/rustman/paths.sh
export CARGO_NET_OFFLINE=true

# The former source-level unit cases have been removed. These are static gates;
# independent process and native journeys remain separately scoped acceptance.
cargo clippy --locked --all-targets --features acceptance -- -D warnings
cargo clippy --locked --manifest-path rustman-iot/Cargo.toml -p rustman-iot-application --all-targets -- -D warnings
bash scripts/rustman/verify-quality.sh boundaries
printf 'Independent workflow static gates passed; process/native evidence is separate.\n'
