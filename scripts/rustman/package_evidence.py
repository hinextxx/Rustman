#!/usr/bin/env python3
"""Package provenance and source notices using Cargo metadata, not license inference."""
import argparse
import datetime
import hashlib
import json
from pathlib import Path
import platform
import subprocess

ROOT = Path(__file__).resolve().parents[2]
MANIFESTS = ("Cargo.toml", "rustman-core/Cargo.toml", "rustman-storage/Cargo.toml", "rustman-iot/Cargo.toml")


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def command(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def inventory(app):
    result = {}
    for path in sorted(app.rglob("*")):
        if path.is_symlink():
            raise ValueError("Unexpected package symlink: " + str(path))
        if path.is_file():
            result[str(path.relative_to(app))] = {"sha256": sha256(path), "bytes": path.stat().st_size,
                                                 "mode": path.stat().st_mode & 0o777}
    if not result:
        raise ValueError("Empty application package")
    return result


def license_files(package):
    directory = Path(package["manifest_path"]).parent
    paths = {path for path in directory.iterdir() if path.is_file()
             and path.name.upper().startswith(("LICENSE", "LICENCE", "NOTICE", "COPYING", "COPYRIGHT"))}
    if package.get("license_file"):
        paths.add(directory / package["license_file"])
    return sorted(paths)


def notices(output):
    target = command("rustc", "-vV").split("host: ")[1].splitlines()[0]
    packages = {}
    for manifest in MANIFESTS:
        metadata = json.loads(command("cargo", "metadata", "--manifest-path", manifest,
                                      "--locked", "--offline", "--format-version", "1",
                                      "--filter-platform", target))
        for package in metadata["packages"]:
            # A conservative resolved-workspace superset includes test/build packages.
            # This is not an assertion that every listed package is linked into the app.
            packages[package["id"]] = package
    output.mkdir(parents=True, exist_ok=False)
    records = []
    for package in sorted(packages.values(), key=lambda p: (p["name"], p["version"], p["id"])):
        key = package["name"] + "-" + package["version"] + "-" + hashlib.sha256(package["id"].encode()).hexdigest()[:12]
        files = []
        for source in license_files(package):
            destination = output / key / source.name
            destination.parent.mkdir(exist_ok=True)
            destination.write_bytes(source.read_bytes())
            files.append({"path": str(destination.relative_to(output)), "sha256": sha256(destination)})
        records.append({"name": package["name"], "version": package["version"],
                        "source": package.get("source") or "workspace or vendored source",
                        "repository": package.get("repository"), "license": package.get("license"),
                        "notice_files": files})
    for source, name in [(ROOT / "rustman-iot/THIRD_PARTY_NOTICES.md", "Industrial-NOTICES.md"),
                         (ROOT / "rustman-iot/Protocol-Parser-MIT.txt", "Protocol-Parser-MIT.txt"),
                         (ROOT / "third_party/spec-engine/LICENSE", "Spec-Engine-MIT.txt"),
                         (ROOT / "rustman-core/third_party/README.md", "Source-patches.md")]:
        (output / name).write_bytes(source.read_bytes())
    data = {"version": 1, "target": target, "scope": "Four resolved workspaces; conservative development/build dependency superset",
            "limitations": ["Cargo declarations and shipped source notices are not legal certification",
                            "Missing source license text requires review before public distribution",
                            "License expressions are preserved verbatim, not interpreted or selected"],
            "packages": records, "missing_source_notices": [p["name"] + "@" + p["version"] for p in records if not p["notice_files"]]}
    (output / "inventory.json").write_text(json.dumps(data, indent=2) + "\n")
    (output / "README.txt").write_text("Rustman dependency source notices\n\n"
        "See inventory.json for declarations, source locations and missing texts.\n"
        "This conservative inventory is not a legal review or a linked-binary SBOM.\n"
        "Original license/notice texts are reproduced without modification.\n")
    print(f"Recorded {len(records)} packages; {len(data['missing_source_notices'])} require missing-text review")


def provenance(app, destination):
    data = {"version": 1, "recorded_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
            "source_commit": command("git", "rev-parse", "HEAD"),
            "tracked_diff_sha256": hashlib.sha256(subprocess.check_output(["git", "diff", "HEAD", "--binary"], cwd=ROOT)).hexdigest(),
            "compiler": command("rustc", "-vV"), "platform": platform.platform(),
            "xcode": command("xcodebuild", "-version") if platform.system() == "Darwin" else None,
            "sdk_version": command("xcrun", "--sdk", "macosx", "--show-sdk-version") if platform.system() == "Darwin" else None,
            "lockfiles": {str(Path(m).with_name("Cargo.lock")): sha256(ROOT / Path(m).with_name("Cargo.lock")) for m in MANIFESTS},
            "signing": "Local ad-hoc signature only; not notarized or identity-attested"
                       if platform.system() == "Darwin" else "Unsigned portable preview",
            "files": inventory(app)}
    destination.write_text(json.dumps(data, indent=2) + "\n")


def verify(app, manifest):
    data = json.loads(manifest.read_text())
    if data.get("version") != 1 or data["files"] != inventory(app):
        raise ValueError("Package contents, permissions or checksums differ from recorded provenance")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["notices", "record", "verify"])
    parser.add_argument("path", type=Path)
    parser.add_argument("--manifest", type=Path)
    args = parser.parse_args()
    if args.mode == "notices":
        notices(args.path)
    elif args.manifest is None:
        parser.error("--manifest is required for record/verify")
    elif args.mode == "record":
        provenance(args.path, args.manifest)
    else:
        verify(args.path, args.manifest)
        print("Package checksums and permissions verified")


if __name__ == "__main__":
    main()
