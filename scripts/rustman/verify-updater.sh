#!/usr/bin/env bash
# Exercise the release producer and the actual client against disposable installation trees.
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/rustman/paths.sh
export PYTHONDONTWRITEBYTECODE=1
unset RUSTMAN_UPDATE_PRIVATE_KEY
mkdir -p "$RUSTMAN_ACCEPTANCE_ROOT"
scratch="$(mktemp -d "$RUSTMAN_ACCEPTANCE_ROOT/signed-updates.XXXXXXXX")"
trap 'rm -rf "$scratch"' EXIT
if [[ "$(uname)" == Darwin && -z ${OPENSSL:-} ]]; then
    export OPENSSL="$(brew --prefix openssl@3)/bin/openssl"
fi
cargo build --manifest-path scripts/rustman/update-patch/Cargo.toml --locked
python3 - "$scratch" "$CARGO_TARGET_DIR/debug/update_patch" <<'PY'
import base64
import json
import os
from pathlib import Path
import plistlib
import random
import resource
import signal
import shutil
import subprocess
import sys
import tarfile
from unittest.mock import patch

sys.path.insert(0, "scripts/rustman")
import update_packages as package
import update_release as release
from package_evidence import inventory

base, tool = map(Path, sys.argv[1:])
key = package.openssl("genpkey", "-algorithm", "Ed25519")
public = package.openssl("pkey", "-pubout", "-outform", "DER", data=key)
pub = base / "public"
pub.write_bytes(base64.b64encode(public[-32:]))
for platform in package.PLATFORMS:
    case = base / platform
    output = case / "releases"
    mac = platform.startswith("macos")
    native_mac = mac and sys.platform == "darwin" and platform == "macos-" + os.uname().machine
    win = platform.startswith("windows")
    name = "Rustman.app" if mac else "Rustman"
    sample = random.Random(53).randbytes(65536)
    for tree, version in [("old", "0.1.2"), ("next", "0.1.3")]:
        root = case / tree / name
        resources = root / "Contents/Resources" if mac else root
        resources.mkdir(parents=True)
        desktop = root / ("Contents/MacOS/Rustman" if mac else "rustman.exe" if win else "rustman")
        desktop.parent.mkdir(parents=True, exist_ok=True)
        desktop.write_bytes(sample[:4000] + version.encode() + sample[4006:])
        desktop.chmod(0o755)
        for helper in ["rustman-storaged", "rustman-iotd", "rustman-sim", "rustman-runner", "rustman-script-worker"]:
            file = resources / (helper + (".exe" if win else ""))
            file.write_bytes(sample + helper.encode())
            file.chmod(0o755)
        (resources / ("obsolete" if tree == "old" else "replacement")).write_text(version)
        notices = resources / "ThirdParty" / ("long-" + "x" * 90)
        notices.mkdir(parents=True)
        (notices / "NOTICE file").write_bytes(b"notice")
        if native_mac:
            shutil.copyfile(tool, desktop)
            (resources / "patch-me").write_bytes(sample[:4000] + version.encode() + sample[4006:])
            (root / "Contents/Info.plist").write_bytes(plistlib.dumps({
                "CFBundleExecutable": "Rustman", "CFBundleIdentifier": package.APP_ID,
                "CFBundleShortVersionString": version, "CFBundlePackageType": "APPL",
                "CFBundleVersion": "1", "CFBundleName": "Rustman",
            }))
        elif mac:
            (root / "Contents/Info.plist").write_text(version)
        package.write_marker(root, platform, version)
        if native_mac:
            subprocess.run(["/usr/bin/codesign", "--force", "--deep", "--sign", "-", root], check=True)
        elif mac:
            seal = root / "Contents/_CodeSignature"
            seal.mkdir()
            (seal / "CodeResources").write_text(version)
    # Use the real publication code twice. Replace only the GitHub transport and trust root.
    baseline = case / "baseline"
    def fetch_local(assets, filename, directory, limit):
        if filename not in assets or (baseline / filename).stat().st_size > limit:
            raise ValueError("Unexpected baseline asset")
        return Path(shutil.copyfile(baseline / filename, directory / filename))

    previous = {"tag_name": "v0.1.1", "draft": False, "prerelease": False, "assets": []}
    for tree, version, destination in [("old", "0.1.2", baseline), ("next", "0.1.3", output)]:
        root = case / tree / name
        packages = case / tree / "packages"
        packaged = package.make_full(root, packages / platform, platform, version)
        files = inventory(root)
        if win:
            files = {path.replace("/", chr(92)): info for path, info in files.items()}
        (packages / platform / "package-provenance.json").write_text(json.dumps({"files": files}))
        destination.mkdir()
        with patch.object(release, "download", fetch_local), patch.object(release, "PUBLIC_KEY", pub):
            release.prepare_platform(platform, version, "Release notes", previous, tool,
                                     packages, packages, destination)
        feed = destination / package.feed_name(platform)
        with patch.dict(os.environ, RUSTMAN_UPDATE_PRIVATE_KEY=key.decode()):
            package.sign_feed(feed, pub)
        if len(list(destination.iterdir())) != (3 if tree == "old" else 4):
            raise ValueError("Unexpected asset count")
        if ("delta" in json.loads(feed.read_bytes())) != (tree == "next"):
            raise ValueError("Unexpected delta availability")
        previous = {"tag_name": "v" + version, "draft": False, "prerelease": False,
                    "assets": [{"name": p.name} for p in destination.iterdir()]}
        if tree == "old":
            # Once an update-capable release exists, a missing asset must not
            # silently disable candidate qualification on the next release.
            for missing in previous["assets"]:
                partial = dict(previous, assets=[a for a in previous["assets"] if a != missing])
                try:
                    with patch.object(release, "download", side_effect=AssertionError):
                        release.restore_baseline(partial, platform, "0.1.3", case)
                except ValueError:
                    continue
                raise ValueError("Incomplete signed baseline was accepted")
    full = output / packaged.name
    delta = output / package.archive_name(platform, "0.1.3", "0.1.2")
    with tarfile.open(delta) as archive:
        index = json.load(archive.extractfile("update.json"))
        if {f["kind"] for f in index["files"]} != {"full", "copy", "patch"}:
            raise ValueError("Expected all three reconstruction strategies")
    print(platform, "full", full.stat().st_size, "delta", delta.stat().st_size)

# Confine a real short write to this child. Choose a limit above every feed
# and below every delta so no extra disk image or consumed free space is needed.
cap = max(f.stat().st_size for f in base.glob("*/releases/*.update.json")) + 32
if cap >= min(f.stat().st_size for f in base.glob("*/releases/*.delta.tar.gz")):
    raise ValueError("The fixtures do not separate feed and delta sizes")

def limit_output():
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    resource.setrlimit(resource.RLIMIT_FSIZE, (cap, resource.getrlimit(resource.RLIMIT_FSIZE)[1]))

limited = subprocess.run([tool.with_name("update_verify"), base, "--limited"],
                         capture_output=True, text=True, preexec_fn=limit_output)
print(limited.stdout, end="")
if limited.returncode:
    raise RuntimeError(limited.stderr or f"Short write probe exited {limited.returncode}")
PY
cargo run --locked --example update_verify -- "$scratch"
cargo build --locked --manifest-path rustman-storage/Cargo.toml --bin rustman-storaged
RUSTMAN_INSTALL_EXERCISE_STORAGE="$CARGO_TARGET_DIR/debug/rustman-storaged" \
    cargo run --locked --example update_install -- "$RUSTMAN_ACCEPTANCE_ROOT"
