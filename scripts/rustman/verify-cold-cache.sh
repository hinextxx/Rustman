#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"
mkdir -p "$rustman_acceptance_root"
evidence="$(mktemp -d "$rustman_acceptance_root/cold-cache-XXXXXX")"
export CARGO_HOME="$evidence/cargo-home"
mkdir -p "$CARGO_HOME"
target="$(rustc -vV | sed -n 's/^host: //p')"
git rev-parse HEAD > "$evidence/source-commit.txt"
rustc -vV > "$evidence/compiler.txt"
shasum -a 256 Cargo.lock rustman-{core,storage,iot}/Cargo.lock > "$evidence/locks-before.sha256"
for manifest in Cargo.toml rustman-core/Cargo.toml rustman-storage/Cargo.toml rustman-iot/Cargo.toml; do
    name="$(printf '%s' "$manifest" | tr '/' '-')"
    cargo fetch --manifest-path "$manifest" --locked --target "$target" > "$evidence/$name-fetch.log" 2>&1
    cargo metadata --manifest-path "$manifest" --locked --offline --filter-platform "$target" \
        --format-version 1 > "$evidence/$name-metadata.json"
done
shasum -a 256 -c "$evidence/locks-before.sha256"
printf 'Cold Cargo registry fetch and offline graph verification passed: %s\n' "$evidence"
printf 'This is not a cold compilation, OS-cache flush, MSRV or cross-platform pass.\n'
