"""Check the complete set of locked DL/T 645 build inputs, including schema files."""

import hashlib
import json
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2] / "third_party"
# Digest of the sorted relative names and file SHA-256s, including Cargo checksums.
SNAPSHOTS = {
    "protocol-parser": "34301c01668e89029b37bc692772a624f5b7cb0a06a103f397ff624e5886c6c5",
    "spec-engine": "26ba4ef1e4f8d6b7609b114298f489f9804f24a7a0d1ba027a8cf12eac78cd7f",
}


def main():
    for name, expected in SNAPSHOTS.items():
        directory = ROOT / name
        files = {}
        for path in directory.rglob("*"):
            if path.is_symlink():
                raise SystemExit(f"Unexpected symbolic link in {name}")
            if path.is_file():
                key = path.relative_to(directory).as_posix()
                files[key] = hashlib.sha256(path.read_bytes()).hexdigest()
        manifest = json.dumps(files, sort_keys=True, separators=(",", ":")).encode()
        if directory.is_symlink() or hashlib.sha256(manifest).hexdigest() != expected:
            raise SystemExit(f"Unexpected files or changes in {name}")
        print(f"Verified {len(files)} files in {name}")


if __name__ == "__main__":
    main()
