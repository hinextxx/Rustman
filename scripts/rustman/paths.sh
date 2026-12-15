#!/usr/bin/env bash
# Source from development entry points so Cargo and packaging agree on output paths.

rustman_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

rustman_target_dir() {
    # Cargo discovers configuration from the working directory, not --manifest-path.
    (cd "$rustman_root" && cargo metadata --manifest-path "$1" \
        --locked --offline --no-deps --format-version 1) \
        | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])'
}

rustman_desktop_target="$(rustman_target_dir "$rustman_root/Cargo.toml")"
# Every helper reuses the desktop's Cargo cache, even on an unconfigured checkout.
export CARGO_TARGET_DIR="$rustman_desktop_target"
rustman_core_target="$(rustman_target_dir "$rustman_root/rustman-core/Cargo.toml")"
rustman_storage_target="$(rustman_target_dir "$rustman_root/rustman-storage/Cargo.toml")"
rustman_iot_target="$(rustman_target_dir "$rustman_root/rustman-iot/Cargo.toml")"

export RUSTMAN_WORK_DIR="${RUSTMAN_WORK_DIR:-$(dirname "$rustman_desktop_target")}"
export RUSTMAN_TMPDIR="${RUSTMAN_TMPDIR:-$RUSTMAN_WORK_DIR/tmp}"
export TMPDIR="$RUSTMAN_TMPDIR"
export CLANG_MODULE_CACHE_PATH="${CLANG_MODULE_CACHE_PATH:-$rustman_desktop_target/clang-module-cache}"
export RUSTMAN_GUI_STORAGE_DIR="${RUSTMAN_GUI_STORAGE_DIR:-$RUSTMAN_WORK_DIR/run}"
export RUSTMAN_LOG_DIR="${RUSTMAN_LOG_DIR:-$RUSTMAN_WORK_DIR/logs}"
export RUSTMAN_PACKAGE_DIR="${RUSTMAN_PACKAGE_DIR:-$RUSTMAN_WORK_DIR/package}"
export RUSTMAN_ACCEPTANCE_ROOT="${RUSTMAN_ACCEPTANCE_ROOT:-$RUSTMAN_WORK_DIR/acceptance}"
rustman_acceptance_root="$RUSTMAN_ACCEPTANCE_ROOT"

# Resolve symlinks too: an innocent-looking alias must not put data inside cargo clean's scope.
python3 - "$rustman_desktop_target" "$rustman_core_target" \
    "$rustman_storage_target" "$rustman_iot_target" <<'PY'
import os
from pathlib import Path
import sys

targets = [Path(value).resolve() for value in sys.argv[1:]]
if len(set(targets)) != 1:
    raise SystemExit("All owned Rustman workspaces must reuse one shared Cargo target")
names = ["RUSTMAN_WORK_DIR", "RUSTMAN_TMPDIR", "RUSTMAN_GUI_STORAGE_DIR",
         "RUSTMAN_LOG_DIR", "RUSTMAN_PACKAGE_DIR", "RUSTMAN_ACCEPTANCE_ROOT"]
if "RUSTMAN_ACCEPTANCE_WORKSPACE" in os.environ:
    names.append("RUSTMAN_ACCEPTANCE_WORKSPACE")
for name in names:
    path = Path(os.environ[name])
    if not path.is_absolute():
        raise SystemExit(f"{name} must be an absolute path: {path}")
    path = path.resolve()
    if any(path == target or target in path.parents for target in targets):
        raise SystemExit(f"{name} must be outside every Cargo target directory: {path}")
PY
mkdir -p "$TMPDIR" "$CLANG_MODULE_CACHE_PATH" "$RUSTMAN_LOG_DIR"
