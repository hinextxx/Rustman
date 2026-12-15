#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$root/scripts/rustman/paths.sh"
cd "$root"

cargo build --manifest-path "$root/rustman-storage/Cargo.toml" --locked --bin rustman-storaged
cargo build --manifest-path "$root/rustman-iot/Cargo.toml" --locked -p rustman-iotd
cargo build --manifest-path "$root/rustman-core/Cargo.toml" --locked -p rustman-sim
cargo build --manifest-path "$root/rustman-core/Cargo.toml" --locked -p rustman-script --bin rustman-script-worker
cargo build --manifest-path "$root/Cargo.toml" --locked

export RUSTMAN_STORAGED_PATH="$rustman_storage_target/debug/rustman-storaged"
export RUSTMAN_IOTD_PATH="$rustman_iot_target/debug/rustman-iotd"
export RUSTMAN_SIM_WORKER="$rustman_core_target/debug/rustman-sim"
export RUSTMAN_SCRIPT_WORKER="$rustman_core_target/debug/rustman-script-worker"
exec "$rustman_desktop_target/debug/rustman" "$@"
