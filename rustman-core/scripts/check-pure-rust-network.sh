#!/bin/sh
set -eu

core_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
desktop_manifest="$core_dir/../Cargo.toml"
registry_root=${CARGO_HOME:-"$HOME/.cargo"}/registry/src

find_registry_crate() {
    crate=$1
    version=$2
    find "$registry_root" -type d -path "*/$crate-$version" -print -quit
}

compare_source_tree() {
    crate=$1
    version=$2
    published=$(find_registry_crate "$crate" "$version")
    vendored="$core_dir/third_party/$crate"
    if [ -z "$published" ]; then
        printf 'Published source for %s %s is not available in Cargo cache.\n' "$crate" "$version" >&2
        exit 1
    fi
    if [ "$crate" = eioc ]; then
        expected=$(mktemp -d)
        trap 'rm -rf "$expected"' EXIT HUP INT TERM
        cp -R "$published/src" "$expected/src"
        patch -s -d "$expected" -p1 < "$core_dir/third_party/patches/eioc-clean-close.patch"
        diff -ru "$expected/src" "$vendored/src"
        rm -rf "$expected"
        trap - EXIT HUP INT TERM
    else
        diff -ru "$published/src" "$vendored/src"
    fi
}

assert_absent() {
    manifest=$1
    package=${2-}
    dependency=$3
    if [ -n "$package" ]; then
        tree=$(cargo tree --manifest-path "$manifest" -p "$package" --all-features -e normal --locked --offline)
    else
        tree=$(cargo tree --manifest-path "$manifest" -e normal --locked --offline)
    fi
    if printf '%s\n' "$tree" | grep -Eq "^[^[:space:]]*$dependency v|[[:space:]]$dependency v"; then
        printf 'Forbidden dependency found: %s\n' "$dependency" >&2
        exit 1
    fi
}

compare_source_tree eioc 0.5.0
compare_source_tree rumqttc 0.25.1

grep -Fq 'default = []' "$core_dir/third_party/eioc/Cargo.toml"
grep -A4 '^\[dependencies.rustls-webpki\]' "$core_dir/third_party/rumqttc/Cargo.toml" \
    | grep -Fq 'default-features = false'

for dependency in ring aws-lc-sys native-tls openssl-sys; do
    assert_absent "$core_dir/Cargo.toml" rustman-network "$dependency"
    assert_absent "$core_dir/Cargo.toml" rustman-simulator "$dependency"
    assert_absent "$core_dir/Cargo.toml" rustman-sim "$dependency"
    assert_absent "$desktop_manifest" "" "$dependency"
done

printf 'Pure-Rust network dependency gate passed.\n'
