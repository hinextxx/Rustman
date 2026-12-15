#!/usr/bin/env bash
# Routine verification: one target, default features, explicit integration cases.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
mode="${1:-checks}"
case "$mode" in checks|network|realtime|all) ;; *)
    printf 'Usage: %s [checks|network|realtime|all]\n' "$0" >&2; exit 2 ;;
esac
source "$root/scripts/rustman/paths.sh"
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1
log="$RUSTMAN_LOG_DIR/dev-$mode.log"
exec 3>&1
trap 'status=$?; if [[ $status -ne 0 ]]; then tail -n 100 "$log" >&3; fi' EXIT

checks() {
    cargo check --locked --bin rustman
    cargo clippy --locked --bin rustman -- -D warnings
    python3 scripts/rustman/dependency_contracts.py
    python3 scripts/rustman/check-simulator-boundaries.py --frozen-only
    for script in scripts/rustman/*.sh; do bash -n "$script"; done
    # Metadata-only feature inspection does not build alternate feature variants.
    bash rustman-core/scripts/check-boundaries.sh
    bash rustman-core/scripts/check-desktop-boundaries.sh
    bash rustman-core/scripts/check-pure-rust-network.sh
    bash rustman-storage/scripts/check-pure-rust.sh
    bash rustman-iot/scripts/check-pure-rust.sh
}

integration() {
    # Select the existing host packages together so their declared development
    # dependencies enable the adapter capabilities; no feature override is needed.
    cargo test --locked --manifest-path rustman-core/Cargo.toml \
        -p rustman-network -p rustman-simulator -p rustman-sim \
        "$@" -- --test-threads=1
}

{
    case "$mode" in
        checks) checks ;;
        network) integration --test network_services --test grpc ;;
        realtime) integration --test network_services --test raw_sockets \
            --test mqtt_service --test secure_realtime ;;
        all) checks; integration --test network_services --test grpc \
            --test raw_sockets --test mqtt_service --test secure_realtime ;;
    esac
} > "$log" 2>&1
printf 'Development %s gate passed: %s\n' "$mode" "$log"
printf 'Native UI, raw serial PTYs and cleanup require separate acceptance.\n'
