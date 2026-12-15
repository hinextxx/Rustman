#!/usr/bin/env python3
"""Guard frozen migration debt and optionally reproduce pinned API limitations."""
import argparse
import hashlib
import json
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REGISTRY = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/src"


def crate(name):
    matches = list(REGISTRY.glob(f"*/{name}"))
    if len(matches) != 1:
        raise SystemExit(f"Expected one cached unmodified {name}; found {len(matches)}")
    return matches[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--frozen-only", action="store_true",
        help="Check frozen implementation hashes without qualifying candidate libraries",
    )
    args = parser.parse_args()
    inventory = json.loads((ROOT / "scripts/rustman/frozen-simulator-sources.json").read_text())
    for name, expected in inventory.items():
        actual = hashlib.sha256((ROOT / name).read_bytes()).hexdigest()
        if actual != expected:
            raise SystemExit(f"Frozen third-party-derived implementation changed: {name}")
    if args.frozen_only:
        print(json.dumps({"frozen_files": len(inventory),
            "scope": "frozen implementation hashes only; upstream API qualification not run"}, indent=2))
        return
    server = (crate("snap7-server-0.1.7") / "Cargo.toml").read_text()
    client = (crate("snap7-client-0.1.7") / "Cargo.toml").read_text()
    # Literal evidence from fixed Cargo-normalized manifests, not a TOML parser.
    assert '[dependencies.snap7-client]\nversion = "0.1.4"' in server
    assert '[dependencies.rustls]\nversion = "0.23"\nfeatures = ["ring"]' in client
    eip = (crate("rust-ethernet-ip-1.2.1") / "src/lib.rs").read_text()
    assert "pub mod simulator" not in eip and "pub mod server" not in eip
    bacnet = (crate("bacnet-server-0.10.1") / "src/server/lifecycle.rs").read_text()
    assert "pub fn database(&self) -> &Arc<RwLock<ObjectDatabase>>" in bacnet
    print(json.dumps({"frozen_files": len(inventory), "scope": "pinned source/API inspection only",
        "s7_dynamics": "deferred: published server pulls unconditional ring",
        "ethernet_ip_dynamics": "deferred: no exported server API in pinned library",
        "bacnet": "public shared database found; wire qualification required"}, indent=2))


if __name__ == "__main__":
    main()
