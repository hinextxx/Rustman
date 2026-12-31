#!/usr/bin/env bash
# Reproduce the published updater's provider dependency without changing any workspace.
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/rustman/paths.sh
mkdir -p "$RUSTMAN_ACCEPTANCE_ROOT"
probe="$(mktemp -d "$RUSTMAN_ACCEPTANCE_ROOT/updater-core.XXXXXXXX")"
mkdir "$probe/src"
cat > "$probe/Cargo.toml" <<'TOML'
[package]
name = "rustman-update-qualification"
version = "0.1.0"
edition = "2021"
[profile.dev]
opt-level = 1
[dependencies]
gpui-updater-core = { version = "=0.5.4", features = ["delta"] }
rustls = { version = "=0.23.36", default-features = false }
ureq = { version = "=3.4.2", default-features = false }
TOML
cat > "$probe/src/main.rs" <<'RS'
use gpui_updater_core::{delta, Version};
use std::{fs, path::PathBuf};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let (a, b, patch) = (root.join("a"), root.join("b"), root.join("patch"));
    for (path, byte) in [(&a, 1u8), (&b, 2)] {
        fs::create_dir(path)?;
        fs::write(path.join("desktop"), [byte; 4096])?;
        fs::write(path.join("helper"), b"unchanged")?;
    }
    let versions = delta::VersionPair::new(Version::new(0,1,2), Version::new(0,1,3));
    println!("{:?}", delta::create(&a, &b, &versions, &patch)?);
    let out = root.join("out");
    delta::apply(&patch, &a, &out)?;
    for name in ["desktop", "helper"] {
        assert_eq!(fs::read(out.join(name))?, fs::read(b.join(name))?);
    }
    fs::write(a.join("helper"), b"modified")?;
    assert!(delta::apply(&patch, &a, &root.join("rejected")).is_err());
    Ok(())
}
RS
cargo run --manifest-path "$probe/Cargo.toml" -- "$probe"
cargo tree --manifest-path "$probe/Cargo.toml" --locked -e normal -i ring
