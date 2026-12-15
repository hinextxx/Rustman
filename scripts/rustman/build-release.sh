#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$root/scripts/rustman/paths.sh"
cd "$root"

build() {
    local manifest=$1
    shift
    cargo build --manifest-path "$root/$manifest" --locked --release "$@"
}

build rustman-storage/Cargo.toml --bin rustman-storaged
build rustman-iot/Cargo.toml -p rustman-iotd
build rustman-core/Cargo.toml -p rustman-sim
build rustman-core/Cargo.toml -p rustman-script --bin rustman-script-worker
build rustman-core/Cargo.toml -p rustman-runner
if [[ "${RUSTMAN_ACCEPTANCE:-0}" == "1" ]]; then
    build Cargo.toml --features acceptance
else
    build Cargo.toml
fi

printf 'Rustman release binaries are ready:\n'
printf '  %s\n' "$rustman_desktop_target/release/rustman"
printf '  %s\n' "$rustman_storage_target/release/rustman-storaged"
printf '  %s\n' "$rustman_iot_target/release/rustman-iotd"
printf '  %s\n' "$rustman_core_target/release/rustman-sim"
printf '  %s\n' "$rustman_core_target/release/rustman-runner"
printf '  %s\n' "$rustman_core_target/release/rustman-script-worker"
