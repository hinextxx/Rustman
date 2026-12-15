#!/usr/bin/env bash
set -euo pipefail

workspace_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
metadata_file="$(mktemp)"
trap 'rm -f "$metadata_file"' EXIT
host="$(rustc -vV | sed -n 's/^host: //p')"
cargo metadata --manifest-path "$workspace_dir/Cargo.toml" --format-version 1 --all-features --locked --offline --filter-platform "$host" > "$metadata_file"

python3 -B - "$metadata_file" "$workspace_dir" <<'PY'
import json
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(sys.argv[2]).parent / "scripts/rustman"))
from dependency_contracts import is_ui_dependency

with open(sys.argv[1]) as source:
    metadata = json.load(source)
workspace_dir = sys.argv[2]
packages = metadata["packages"]
packages_by_name = {}
for package in packages:
    packages_by_name.setdefault(package["name"], []).append(package)
policy_roots = {"rustman-domain", "rustman-application", "rustman-protocol-api", "rustman-protocol-runtime", "rustman-simulator-api", "rustman-script-api", "rustman-infrastructure"}
adapter_roots = {"rustman-network", "rustman-simulator"}
roots = sorted((policy_roots | adapter_roots) & packages_by_name.keys())
forbidden = {"gpui", "gpui-component", "turso", "turso_core", "rusqlite", "libsqlite3-sys", "native-tls", "ring", "aws-lc-rs", "aws-lc-sys", "reqwest", "rumqttc", "rust_socketio", "boa_engine"}
platform = {"windows-sys", "linux-raw-sys", "core-foundation-sys", "js-sys"}
violations = []
for owner in roots:
    tree = subprocess.run(
        [
            "cargo", "tree", "--manifest-path", f"{workspace_dir}/Cargo.toml",
            "-p", owner, "--all-features", "-e", "normal,build", "--prefix", "none",
            "--format", "{p}", "--locked", "--offline",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    dependencies = {line.split()[0] for line in tree.stdout.splitlines() if line.strip()}
    for name in dependencies:
        is_adapter = owner in adapter_roots
        forbidden_here = {"gpui", "gpui-component", "rustman-application"} if is_adapter else forbidden
        invalid_layer = name != owner and (
            (name.startswith(("rustman-storage", "rustman-iot", "rustman-network", "rustman-simulator", "rustman-infrastructure"))
                and not (owner == "rustman-infrastructure" and name in {"rustman-storage-api", "rustman-simulator", "rustman-simulator-api"})
                and not (owner == "rustman-application" and name == "rustman-simulator-api")
                and not (owner == "rustman-simulator" and name == "rustman-simulator-api"))
            or (owner == "rustman-domain" and name in {"rustman-application", "rustman-protocol-api", "rustman-protocol-runtime"})
            or (owner in {"rustman-protocol-api", "rustman-protocol-runtime"} and name == "rustman-application")
            or (owner != "rustman-protocol-runtime" and name == "rustman-protocol-runtime")
        )
        if name in forbidden_here or is_ui_dependency(name) or invalid_layer:
            violations.append(f'{owner} depends on forbidden adapter/UI package {name}')
        packages_for_name = packages_by_name.get(name, [])
        # prettyplease 0.2.37 uses links only to publish VERSION metadata to prost-build.
        # Its reviewed Rust-only build script emits no compiler or linker directives.
        metadata_only = name == "prettyplease" and all(p["version"] == "0.2.37" and p.get("links") == "prettyplease02" for p in packages_for_name)
        has_native_link = not metadata_only and any(package.get("links") for package in packages_for_name)
        if not is_adapter and name not in platform and (name.endswith("-sys") or has_native_link):
            violations.append(f'{owner} depends on unreviewed native-linked package {name}')
for owner in ("rustman-runner-host", "rustman-runner"):
    tree = subprocess.run(["cargo", "tree", "--manifest-path", f"{workspace_dir}/Cargo.toml", "-p", owner, "-e", "normal,build", "--prefix", "none", "--locked", "--offline"], check=True, capture_output=True, text=True)
    names = {line.split()[0] for line in tree.stdout.splitlines() if line.strip()}
    if any(is_ui_dependency(name) for name in names) or names & {"turso", "turso_core", "libsqlite3-sys", "native-tls", "ring", "aws-lc-rs", "aws-lc-sys", "boa_engine"}:
        violations.append(f"Headless composition contains GUI/database/foreign TLS/in-process script implementation: {owner}")
if len(roots) != 9:
    violations.append("Expected all nine independent core packages")
if violations:
    raise SystemExit("\n".join(sorted(set(violations))))
print("Core dependency boundary checks passed (normal/build graph; not a whole-product purity certification).")
PY
