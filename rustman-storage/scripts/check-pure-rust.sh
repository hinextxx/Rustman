#!/usr/bin/env bash
set -euo pipefail

workspace_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$workspace_dir/../scripts/rustman/paths.sh"
cd "$rustman_root"
manifest="$workspace_dir/Cargo.toml"

cargo build --quiet --manifest-path "$manifest" --bin rustman-storaged

simsimd_tree="$(cargo tree --manifest-path "$manifest" -i simsimd)"
if [[ "$simsimd_tree" != *"$workspace_dir/crates/simsimd-pure"* ]]; then
    printf 'Turso resolved the native SimSIMD package instead of simsimd-pure.\n' >&2
    exit 1
fi

aegis_features="$(cargo tree --manifest-path "$manifest" -e features -i aegis)"
if [[ "$aegis_features" != *'aegis feature "pure-rust"'* ]]; then
    printf 'Turso encryption did not enable the pure-Rust AEGIS backend.\n' >&2
    exit 1
fi

if find "$rustman_storage_target" -path '*/build/aegis-*/output' -type f -exec grep -l 'rustc-link-lib=static=aegis' {} + | grep -q .; then
    printf 'AEGIS emitted a native static-library link directive.\n' >&2
    exit 1
fi

if find "$workspace_dir" -path '*/target' -prune -o -name build.rs -print | grep -q .; then
    printf 'Rustman storage crates must not contain native build scripts.\n' >&2
    exit 1
fi

printf 'Pure Rust storage dependency audit passed.\n'
