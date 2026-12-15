#!/usr/bin/env bash
set -euo pipefail

workspace_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="${1:-$workspace_dir/Cargo.toml}"
metadata="$(cargo metadata --locked --format-version 1 --manifest-path "$manifest")"

violations="$(printf '%s' "$metadata" | python3 -c '
import json
import sys

metadata = json.load(sys.stdin)
violations = []
platform_metadata = {
    "core-foundation-sys",
    # io-kit-sys 0.4.1 contains Rust declarations and links only the macOS IOKit framework.
    "io-kit-sys",
    "js-sys",
    "linux-raw-sys",
    "wasm-bindgen-shared",
    "windows-sys",
}
for package in metadata["packages"]:
    name = package["name"]
    if name == "io-kit-sys" and package["version"] != "0.4.1":
        violations.append("Unreviewed io-kit-sys version " + package["version"])
    # These packages contain Rust declarations or generated platform metadata, not C/C++ sources.
    if name not in platform_metadata and (name.endswith("-sys") or package.get("links")):
        violations.append("{} {}".format(name, package["version"]))
print("\n".join(sorted(violations)))
')"

if [[ -n "$violations" ]]; then
    printf 'Native-linked dependencies are not allowed:\n%s\n' "$violations" >&2
    exit 1
fi

printf 'Pure Rust dependency audit passed.\n'
