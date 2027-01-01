"""Prepare verified update archives in CI, then sign their feeds in a separate step."""
import argparse
import base64
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

from package_evidence import ROOT, inventory, sha256
from update_packages import (APP_ID, MAX_ARCHIVE, MAX_FILE, MAX_FILES, MAX_METADATA,
                             MAX_TREE, PLATFORMS, archive_name, check_identity, check_marker,
                             checked_path, describe, feed_name, file_mode, make_delta,
                             make_feed, openssl, sign_feed, verify_feed, version_tuple)


PUBLIC_KEY = ROOT / "scripts/rustman/update-public-key.txt"
BASELINE = "0.1.2"


def entry(entries, name, limit):
    item = next(entries, None)
    if (item is None or item.type != tarfile.REGTYPE or item.name != name
            or not 0 <= item.size <= limit):
        raise ValueError(f"Expected an ordinary, size-bounded {name} in the update archive")
    return item


def rebuild(path, root, platform, version, *, previous=None, base=None, tool=None):
    """Independently read back each archive without extracting tar paths or links."""
    check_identity(platform, version, previous)
    if not 0 < path.stat().st_size <= MAX_ARCHIVE:
        raise ValueError("Invalid update size")
    root.mkdir()
    with tarfile.open(path, mode="r|gz") as archive:
        entries = iter(archive)
        metadata = entry(entries, "update.json", MAX_METADATA)
        index = json.loads(archive.extractfile(metadata).read())
        files = index.pop("files")
        expected = {"schema": 1, "platform": platform, "version": version, "from": previous}
        if index != expected or not 0 < len(files) <= MAX_FILES:
            raise ValueError("Incorrect update index")
        names = set()
        total = 0
        for item in files:
            name = checked_path(item["path"])
            kind = item["kind"]
            total += item["size"]
            if (name.lower() in names or not 0 <= item["size"] <= MAX_FILE or total > MAX_TREE
                    or item["mode"] not in (0o644, 0o755)):
                raise ValueError("Invalid update entry")
            names.add(name.lower())
            target = root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            if kind != "full":
                if (base is None or kind not in ("copy", "patch")
                        or sha256(base / name) != item["base_sha256"]):
                    raise ValueError("Unexpected update base")
            elif item["base_sha256"] is not None:
                raise ValueError("Full files cannot depend on the previous release")
            if kind == "copy":
                shutil.copyfile(base / name, target)
            else:
                payload = entry(entries, "payload/" + name, MAX_FILE)
                if kind == "patch":
                    with tempfile.TemporaryDirectory() as scratch:
                        patch = Path(scratch) / "patch"
                        patch.write_bytes(archive.extractfile(payload).read())
                        subprocess.run([tool, "--apply", base / name, patch, target], check=True)
                else:
                    with target.open("xb") as handle:
                        shutil.copyfileobj(archive.extractfile(payload), handle)
            if target.stat().st_size != item["size"] or sha256(target) != item["sha256"]:
                raise ValueError("Reconstructed file does not match update index")
            target.chmod(item["mode"])
        if next(entries, None) is not None:
            raise ValueError("Unexpected additional update payload")
    check_marker(root, platform, version, (item["path"] for item in files))


def load_evidence(path):
    files = json.loads(path.read_bytes())["files"]
    # Portable evidence is recorded with the originating OS's path separators.
    return {name.replace("\\", "/"): {**details, "mode": file_mode(details["mode"])}
            for name, details in files.items()}


def download(assets, name, directory, limit):
    asset = assets[name]
    if (asset["state"] != "uploaded" or not 0 < asset["size"] <= limit
            or not isinstance(asset["id"], int)):
        raise ValueError("Invalid previous release asset")
    destination = directory / name
    endpoint = f"repos/{os.environ['GH_REPO']}/releases/assets/{asset['id']}"
    with destination.open("xb") as handle:
        subprocess.run(["gh", "api", "-H", "Accept: application/octet-stream", endpoint],
                       stdout=handle, check=True)
    if destination.stat().st_size != asset["size"]:
        raise ValueError("Incomplete previous release asset")
    return destination


def restore_baseline(release, platform, version, scratch):
    assets = {asset["name"]: asset for asset in release["assets"]}
    name = feed_name(platform)
    tag = release["tag_name"]
    previous = tag.removeprefix("v")
    check_identity(platform, version, previous)
    if tag != "v" + previous or release["draft"] or release["prerelease"]:
        raise ValueError("Expected an earlier stable release")
    if name not in assets and version_tuple(previous) < (0, 1, 2):
        print(f"{platform}: no published update feed yet, producing a complete update")
        return None
    full = archive_name(platform, previous)
    if not {name, name + ".sig", full} <= assets.keys():
        raise ValueError("Previous updater-enabled stable release is missing signed assets")
    def fetch(filename, limit):
        return download(assets, filename, scratch, limit)

    rebuild_baseline(platform, previous, scratch / "base", fetch)
    return previous


def rebuild_baseline(platform, previous, output, fetch):
    name = feed_name(platform)
    full = archive_name(platform, previous)
    feed = fetch(name, 65536)
    fetch(name + ".sig", 128)
    verify_feed(feed, PUBLIC_KEY)
    data = json.loads(feed.read_bytes())
    if (data["schema"] != 1 or data["app"] != APP_ID or data["platform"] != platform
            or data["version"] != previous or data["full"]["name"] != full):
        raise ValueError("Previous release metadata does not match its tag or platform")
    archive = fetch(full, MAX_ARCHIVE)
    if describe(archive) != data["full"]:
        raise ValueError("Previous archive does not match its signed feed")
    rebuild(archive, output, platform, previous)


def verify_candidate(scratch, feed, verifier, platform, previous, version):
    # The complete old installation was already authenticated with the production
    # public key. Give only the unpublished candidate feed a throwaway signature.
    # Keep the private material and the test signature out of the release folder.
    key = openssl("genpkey", "-algorithm", "Ed25519")
    public = openssl("pkey", "-pubout", "-outform", "DER", data=key)
    (scratch / "public").write_bytes(base64.b64encode(public[-32:]))
    copy = scratch / "candidate.json"
    shutil.copyfile(feed, copy)
    sign_feed(copy, scratch / "public", temporary_key=key.decode("ascii"))
    app_name = "Rustman.app" if platform.startswith("macos-") else "Rustman"
    (scratch / "base").rename(scratch / app_name)
    env = os.environ.copy()
    for name in ("GH_TOKEN", "GITHUB_TOKEN", "RUSTMAN_UPDATE_PRIVATE_KEY"):
        env.pop(name, None)
    subprocess.run([verifier, "--candidate", scratch, feed.parent, platform, previous, version],
                   check=True, env=env)


def prepare_platform(platform, version, notes, release, patch_tool, packages, evidence, output):
    full = archive_name(platform, version)
    archive = packages / platform / full
    proof = load_evidence(evidence / platform / "package-provenance.json")
    with tempfile.TemporaryDirectory(prefix="update-check.") as temporary:
        scratch = Path(temporary)
        root = scratch / "current"
        rebuild(archive, root, platform, version)
        if inventory(root) != proof:
            raise ValueError("Update differs from the verified desktop package")
        shutil.copyfile(archive, output / full)
        baseline = previous = restore_baseline(release, platform, version, scratch)
        if previous:
            base = scratch / "base"
            delta = make_delta(base, root, scratch, platform, previous, version, patch_tool)
            if delta.stat().st_size < archive.stat().st_size:
                rebuilt = scratch / "reconstructed"
                rebuild(delta, rebuilt, platform, version,
                        previous=previous, base=base, tool=patch_tool)
                if inventory(rebuilt) != proof:
                    raise ValueError("Delta differs from the verified desktop package")
                shutil.copyfile(delta, output / delta.name)
                print(f"{platform}: verified {delta.stat().st_size} byte delta from {previous}")
            else:
                print(f"{platform}: complete update is smaller, omitting this delta")
                previous = None
        feed = make_feed(output, platform, version, notes, previous)
        if baseline:
            verify_candidate(scratch, feed, patch_tool.with_name("update_verify"),
                             platform, baseline, version)
        complete = archive.stat().st_size
        offered = delta.stat().st_size if previous else complete
        saved = complete - offered
        print(f"{platform}: full {complete}, selected {offered}, saved {saved} bytes "
              f"({100 * saved / complete:.2f}%)")
        return (platform, baseline, complete, offered if previous else None)


def size_report(results):
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if not summary:
        return
    with open(summary, "a", encoding="utf-8") as out:
        print("## Verified desktop updates\n", file=out)
        print("| Platform | Baseline | Full bytes | Offered delta bytes | Saved bytes | Reduction |",
              file=out)
        print("| --- | --- | ---: | ---: | ---: | ---: |", file=out)
        for platform, previous, complete, delta in results:
            saved = complete - (delta or complete)
            print(f"| {platform} | {previous or 'Initial'} | {complete:,} | "
                  f"{format(delta, ',') if delta else 'Full only'} | {saved:,} | "
                  f"{100 * saved / complete:.2f}% |", file=out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("prepare", "sign"))
    parser.add_argument("--patch-tool", type=Path)
    parser.add_argument("--version")
    args = parser.parse_args()
    output = Path("dist")
    if args.command == "sign":
        for platform in PLATFORMS:
            sign_feed(output / feed_name(platform), PUBLIC_KEY)
        return
    if not args.patch_tool or not args.version:
        parser.error("Prepare requires --patch-tool and --version")
    release = json.loads(Path("previous-release.json").read_bytes())
    if release["tag_name"] != "v" + BASELINE:
        raise ValueError("Latest release differs from the signed baseline checked by native jobs")
    notes = Path("notes.md").read_text(encoding="utf-8")
    results = [prepare_platform(platform, args.version, notes, release, args.patch_tool,
                                Path("packages"), Path("evidence"), output)
               for platform in PLATFORMS]
    size_report(results)


if __name__ == "__main__":
    main()
