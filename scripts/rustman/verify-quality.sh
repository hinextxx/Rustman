#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
mode="${1:-all}"
case "$mode" in all|boundaries|core|desktop|fetch) ;; *) printf 'Usage: %s [all|boundaries|core|desktop|fetch]\n' "$0" >&2; exit 2 ;; esac

if [[ "$mode" == fetch ]]; then
    for manifest in Cargo.toml rustman-core/Cargo.toml rustman-storage/Cargo.toml rustman-iot/Cargo.toml; do
        cargo fetch --manifest-path "$manifest" --locked
    done
    # Patched crates are not fetched from crates.io by Cargo; the source audit needs both copies.
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    for package in eioc@0.5.0 rumqttc@0.25.1; do
        (cd "$scratch" && cargo info --registry crates-io "$package")
    done
    exit 0
fi

if [[ "$mode" == all || "$mode" == boundaries ]]; then
python3 scripts/rustman/dependency_contracts.py
for script in scripts/rustman/*.sh; do
    bash -n "$script"
done

bash rustman-core/scripts/check-boundaries.sh
bash rustman-core/scripts/check-desktop-boundaries.sh
bash rustman-core/scripts/check-pure-rust-network.sh
bash rustman-storage/scripts/check-pure-rust.sh
bash rustman-iot/scripts/check-pure-rust.sh

if rg -n 'crate::(app|models|cli|tui)(::|\b)' \
    src/main.rs \
    src/gui/mod.rs \
    src/gui/actions.rs \
    src/gui/environment.rs \
    src/gui/export.rs \
    src/gui/industrial \
    src/gui/installation.rs \
    src/gui/intent.rs \
    src/gui/legacy.rs \
    src/gui/native_bridge/inventory.rs \
    src/gui/native_bridge/inventory \
    src/gui/native_bridge/payloads.rs \
    src/gui/native_bridge/payloads \
    src/gui/native_bridge/preflight.rs \
    src/gui/native_bridge/resolution.rs \
    src/gui/native_controller.rs \
    src/gui/native_controller \
    src/gui/native_migration.rs \
    src/gui/native_session.rs \
    src/gui/native_session \
    src/gui/workspace_backup.rs \
    src/gui/protocol \
    src/gui/realtime \
    src/gui/run.rs \
    src/gui/session.rs \
    src/gui/snapshot.rs \
    src/gui/storage.rs \
    src/gui/theme.rs \
    src/gui/update.rs \
    src/gui/update \
    src/gui/views \
    rustman-core/crates/*/src; then
    printf 'The Rustman runtime still imports a removed host module.\n' >&2
    exit 1
fi

metadata="$(cargo metadata --manifest-path Cargo.toml --locked --no-deps --format-version 1)"
if ! printf '%s\n' "$metadata" | rg -q '"name":"rustman"'; then
    printf 'The repository root is not the Rustman package.\n' >&2
    exit 1
fi

fi

if [[ "$mode" == all || "$mode" == core ]]; then
cargo test --manifest-path rustman-storage/Cargo.toml --workspace --test '*' --locked
cargo test --manifest-path rustman-core/Cargo.toml --workspace --all-features --test '*' --locked
cargo check --manifest-path rustman-core/Cargo.toml -p rustman-application --example native_acceptance_data --locked
cargo test --manifest-path rustman-iot/Cargo.toml --workspace --test '*' --locked
cargo clippy --manifest-path rustman-core/Cargo.toml --workspace --all-features --all-targets --locked -- -D warnings
cargo clippy --manifest-path rustman-storage/Cargo.toml --workspace --all-targets --locked -- -D warnings -A clippy::cast_lossless
cargo clippy --manifest-path rustman-iot/Cargo.toml --workspace --all-targets --locked -- -D warnings
fi

if [[ "$mode" == all || "$mode" == desktop ]]; then
cargo check --manifest-path Cargo.toml --locked
cargo clippy --manifest-path Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path Cargo.toml --all-targets --features acceptance --locked -- -D warnings
fi
printf 'Rustman %s quality gate passed.\n' "$mode"
