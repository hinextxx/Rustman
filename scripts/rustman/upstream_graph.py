"""Read the active host graph and verify unchanged cached registry sources.

Metadata inventories packages but can retain inactive weak optional dependencies.
Cargo tree decides which normal/build edges belong to the selected host recipe.
This is a prerequisite audit, not wire, storage or complete purity qualification.
"""
import hashlib
from pathlib import Path
import re
import subprocess
import tarfile

NATIVE = {"ring", "aws-lc-sys", "aws-lc-fips-sys", "openssl-sys", "native-tls",
          "libsqlite3-sys", "simsimd", "libz-sys", "zstd-sys", "lz4-sys"}


def inspect_active_graph(graph, manifest, host, output):
    tree = subprocess.check_output([
        "cargo", "tree", "--offline", "--locked", "--manifest-path", str(manifest),
        "--target", host, "-e", "normal,build", "--prefix", "depth",
        "--format", "{p}|{f}"], text=True, timeout=60)
    (output / "active-tree.txt").write_text(tree)
    packages = {(p["name"], p["version"]): p for p in graph["packages"]}
    path, visited, native, scripts, links, sources = [], set(), [], [], [], []
    for line in tree.splitlines():
        matched = re.fullmatch(r"(\d+)([\w-]+) v([\w.+-]+)(?: [^|]*)?\|(.*)", line)
        if not matched:
            raise ValueError(f"Unrecognized cargo tree row: {line}")
        depth, name, version, features = matched.groups()
        key = (name, version)
        path = path[:int(depth)] + [name + "@" + version]
        if key in visited:
            continue
        visited.add(key)
        package = packages[key]
        item = {"path": path, "source": package["source"],
                "features": features.removesuffix(" (*)").split(",") if features else [],
                "license": package["license"], "rust_version": package["rust_version"],
                "manifest_path": package["manifest_path"]}
        if int(depth) != 0:
            sources.append(item)
        if name in NATIVE:
            native.append(item)
        if package.get("links"):
            links.append(dict(item, links=package["links"]))
        if any("custom-build" in target["kind"] for target in package["targets"]):
            scripts.append(item)
    return {"status": "rejected-native-dependency" if native else "requires-source-and-runtime-qualification",
            "native_paths": native, "build_scripts": scripts, "native_links": links,
            "resolved_normal_build": sources}


def verify_registry_sources(sources):
    verified = []
    for package in sources:
        if not (package["source"] or "").startswith("registry+"):
            raise ValueError("Candidate source is not an unchanged registry package")
        directory = Path(package["manifest_path"]).parent
        archive = directory.parents[1].parent / "cache" / directory.parent.name / (directory.name + ".crate")
        expected_files = set()
        with tarfile.open(archive, "r:gz") as source:
            for entry in source.getmembers():
                if entry.isdir():
                    continue
                if not entry.isfile():
                    raise ValueError(f"Review non-file registry archive entry: {entry.name}")
                relative = Path(entry.name).relative_to(directory.name)
                if ".." in relative.parts:
                    raise ValueError("Invalid registry archive path")
                expected_files.add(relative)
                if source.extractfile(entry).read() != (directory / relative).read_bytes():
                    raise ValueError(f"Changed upstream source: {directory / relative}")
        actual_files = {p.relative_to(directory) for p in directory.rglob("*") if p.is_file()}
        extra = actual_files - expected_files - {Path(".cargo-ok"), Path(".cargo-checksum.json")}
        if extra:
            raise ValueError(f"Unexpected upstream files in {directory}: {extra}")
        verified.append({"package": package["path"][-1],
                         "checksum": hashlib.sha256(archive.read_bytes()).hexdigest()})
    return verified
