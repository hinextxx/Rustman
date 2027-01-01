"""Create complete and incremental Rustman installation trees and signed feeds."""
import argparse
import base64
import gzip
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import tarfile
import tempfile

from package_evidence import sha256


PLATFORMS = ("macos-arm64", "macos-x86_64", "linux-x86_64", "windows-x86_64")
MAX_FILE = 256 << 20
MAX_ARCHIVE = 512 << 20
MAX_TREE = 1 << 30
MAX_METADATA = 16 << 20
MAX_FILES = 20_000
APP_ID = "io.rustman.desktop"


def version_tuple(version):
    if not re.fullmatch(r"(?:0|[1-9][0-9]{0,18})(?:\.(?:0|[1-9][0-9]{0,18})){2}", version):
        raise ValueError("Expected a stable numeric version")
    return tuple(map(int, version.split(".")))


def check_identity(platform, version, previous=None):
    target = version_tuple(version)
    if platform not in PLATFORMS or (previous is not None and version_tuple(previous) >= target):
        raise ValueError("Unexpected platform or version direction")


def json_bytes(data):
    return (json.dumps(data, ensure_ascii=False, separators=(",", ":")) + "\n").encode()


def checked_path(name):
    path = PurePosixPath(name)
    if (not path.parts or path.is_absolute() or path.as_posix() != name or ".." in path.parts
            or any(c in name for c in ("\\", ":", "\0")) or not name.isprintable()
            or len(name.encode()) > 2048 or len(path.parts) > 64):
        raise ValueError("Unsafe update path")
    for part in path.parts:
        if (len(part.encode()) > 255 or part.endswith((".", " "))
                or re.fullmatch(r"(?:AUX|CON|NUL|PRN|CONIN\$|CONOUT\$|COM[0-9]|LPT[0-9])",
                                part.split(".")[0].upper())):
            raise ValueError("Invalid update file name")
    return name


def tree_paths(root):
    for path in sorted(root.rglob("*")):
        if path.is_symlink() or (not path.is_dir() and not path.is_file()):
            raise ValueError("Only ordinary files and directories are supported")
        if path.is_file():
            yield checked_path(path.relative_to(root).as_posix())


def marker_path(platform):
    prefix = "Contents/Resources/" if platform.startswith("macos-") else ""
    return prefix + "rustman-install.json"


def write_marker(root, platform, version):
    check_identity(platform, version)
    name = marker_path(platform)
    marker = root / name
    names = set(tree_paths(root))
    if platform.startswith("macos-"):
        names.discard("Contents/_CodeSignature/CodeResources")
    names.add(name)
    marker.write_bytes(json_bytes({"schema": 1, "platform": platform, "version": version,
                                   "files": sorted(names)}))
    return marker


def check_marker(root, platform, version, names):
    marker = json.loads((root / marker_path(platform)).read_bytes())
    expected = sorted(name for name in names if not (
        platform.startswith("macos-") and name == "Contents/_CodeSignature/CodeResources"))
    if marker != {"schema": 1, "platform": platform, "version": version, "files": expected}:
        raise ValueError("Installation marker does not match package contents")


def archive_name(platform, version, previous=None):
    check_identity(platform, version, previous)
    suffix = "full" if previous is None else f"from-{previous}.delta"
    return f"Rustman-{version}-{platform}.{suffix}.tar.gz"


def feed_name(platform):
    if platform not in PLATFORMS:
        raise ValueError("Unexpected update platform")
    return f"Rustman-{platform}.update.json"


def file_mode(mode):
    return 0o755 if mode & 0o111 else 0o644


def add_file(archive, name, handle, size):
    entry = tarfile.TarInfo(name)
    entry.size = size
    archive.addfile(entry, handle)


def prepare_payload(target, base, patch, patch_tool):
    size = target.stat().st_size
    if size > MAX_FILE:
        raise ValueError("File exceeds update limit")
    digest = sha256(target)
    if base and base.is_file():
        base_hash = sha256(base)
        if base_hash == digest:
            return "copy", digest, base_hash, None
        if size >= 1024 and base.stat().st_size:
            subprocess.run([patch_tool, base, target, patch], check=True)
            # Raw bsdiff data compresses well even when larger than the input.
            if (patch.stat().st_size <= MAX_FILE and
                    len(gzip.compress(patch.read_bytes(), compresslevel=6)) <
                    len(gzip.compress(target.read_bytes(), compresslevel=6))):
                return "patch", digest, base_hash, patch
    return "full", digest, None, target


def build_archive(root, output, platform, version, previous_root=None, previous=None,
                  patch_tool=None):
    path = output / archive_name(platform, version, previous)
    output.mkdir(parents=True, exist_ok=True)
    names = list(tree_paths(root))
    check_marker(root, platform, version, names)
    if (len(names) > MAX_FILES or len(set(n.lower() for n in names)) != len(names)
            or sum((root / n).stat().st_size for n in names) > MAX_TREE):
        raise ValueError("Installation tree exceeds update limits")
    with tempfile.TemporaryDirectory() as scratch:
        records, payload = [], []
        for i, name in enumerate(names):
            target = root / name
            base = previous_root / name if previous_root else None
            kind, digest, base_hash, source = prepare_payload(
                target, base, Path(scratch) / str(i), patch_tool)
            stat = target.stat()
            records.append({"path": name, "size": stat.st_size, "sha256": digest,
                            "mode": file_mode(stat.st_mode), "kind": kind,
                            "base_sha256": base_hash})
            if source:
                payload.append((name, source))
        metadata = json_bytes({"schema": 1, "version": version, "platform": platform,
                               "from": previous, "files": records})
        if len(metadata) > MAX_METADATA:
            raise ValueError("Update metadata exceeds size limit")
        with gzip.GzipFile(path, "wb", compresslevel=6, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as archive:
                add_file(archive, "update.json", io.BytesIO(metadata), len(metadata))
                for name, source in payload:
                    with source.open("rb") as handle:
                        add_file(archive, "payload/" + name, handle, source.stat().st_size)
                if archive.offset + tarfile.RECORDSIZE > MAX_TREE + (64 << 20):
                    raise ValueError("Update would exceed the client's tar stream limit")
    if path.stat().st_size > MAX_ARCHIVE:
        raise ValueError("Compressed update exceeds size limit")
    return path


def make_full(root, output, platform, version):
    return build_archive(root, output, platform, version)


def make_delta(previous_root, root, output, platform, previous, version, patch_tool):
    check_marker(previous_root, platform, previous, tree_paths(previous_root))
    return build_archive(root, output, platform, version, previous_root, previous, patch_tool)


def describe(path):
    return {"name": path.name, "size": path.stat().st_size, "sha256": sha256(path)}


def make_feed(output, platform, version, notes, previous=None):
    if len(notes.encode()) > 32768:
        raise ValueError("Release notes exceed update limit")
    full = describe(output / archive_name(platform, version))
    feed = {"schema": 1, "app": APP_ID, "version": version, "platform": platform,
            "notes": notes, "full": full}
    if previous:
        delta = describe(output / archive_name(platform, version, previous))
        if delta["size"] < full["size"]:
            feed["delta"] = {"from": previous, **delta}
    path = output / feed_name(platform)
    data = json_bytes(feed)
    if len(data) > 65536:
        raise ValueError("Update feed exceeds size limit")
    path.write_bytes(data)
    return path


def openssl(*args, data=None):
    env = os.environ.copy()
    env.pop("RUSTMAN_UPDATE_PRIVATE_KEY", None)
    tool = env.get("OPENSSL", "openssl")
    return subprocess.run([tool, *args], input=data, env=env, stdout=subprocess.PIPE,
                          check=True).stdout


def verify_feed(feed, public_key):
    key = base64.b64decode(public_key.read_bytes().strip(), validate=True)
    signature = base64.b64decode(feed.with_suffix(".json.sig").read_bytes().strip(), validate=True)
    if len(key) != 32 or len(signature) != 64 or feed.stat().st_size > 65536:
        raise ValueError("Invalid update verification input")
    with tempfile.TemporaryDirectory() as scratch:
        der = Path(scratch) / "public.der"
        sig = Path(scratch) / "signature"
        # SubjectPublicKeyInfo for id-Ed25519 followed by the raw 32-byte public key.
        der.write_bytes(bytes.fromhex("302a300506032b6570032100") + key)
        sig.write_bytes(signature)
        openssl("pkeyutl", "-verify", "-rawin", "-in", feed, "-pubin",
                "-inkey", der, "-keyform", "DER", "-sigfile", sig)


def sign_feed(feed, public_key, *, temporary_key=None):
    secret = (temporary_key if temporary_key is not None
              else os.environ.get("RUSTMAN_UPDATE_PRIVATE_KEY", ""))
    if not secret.startswith("-----BEGIN PRIVATE KEY-----"):
        raise ValueError("RUSTMAN_UPDATE_PRIVATE_KEY is missing or not an Ed25519 PKCS#8 key")
    # Supply the key over stdin only. Never put it in arguments or an artifact.
    signature = openssl("pkeyutl", "-sign", "-rawin", "-in", feed, "-inkey", "/dev/stdin",
                        data=secret.encode())
    path = feed.with_suffix(".json.sig")
    path.write_bytes(base64.b64encode(signature) + b"\n")
    try:
        verify_feed(feed, public_key)
    except Exception:
        path.unlink()
        raise
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("marker", "full"))
    parser.add_argument("root", type=Path)
    parser.add_argument("platform", choices=PLATFORMS)
    parser.add_argument("version")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.command == "marker":
        print(write_marker(args.root, args.platform, args.version))
    elif args.output:
        print(make_full(args.root, args.output, args.platform, args.version))
    else:
        parser.error("A full update requires --output")


if __name__ == "__main__":
    main()
