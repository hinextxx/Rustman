"""Refuse a rebuild while the isolated native app still owns its loaded image."""
import os
from pathlib import Path
import plistlib
import re
import subprocess
import sys


def main():
    root, desktop = map(Path, sys.argv[1:])
    bundle = root / "dev-native" / "Rustman Development.app"
    alias = bundle / "Contents/MacOS/RustmanDevelopment"
    logs = str(root / "dev-native/logs")
    info = bundle / "Contents/Info.plist"
    if info.exists():
        with info.open("rb") as stream:
            logs = plistlib.load(stream).get("LSEnvironment", {}).get("RUSTMAN_LOG_DIR", logs)
    # macOS may report the resolved Cargo executable, not the bundle symlink.
    identities = {str(alias), str(desktop), os.path.realpath(desktop)}
    processes = subprocess.check_output(
        ["ps", "-ww", "-axo", "pid=,comm="], text=True
    )
    for line in processes.splitlines():
        pid, executable = line.strip().split(None, 1)
        if executable not in identities:
            continue
        # Inspect only candidate Rustman processes and never print their environment.
        result = subprocess.run(
            ["ps", "eww", "-p", pid, "-o", "command="],
            capture_output=True, text=True, check=False,
        )
        if result.returncode != 0:
            raise SystemExit("Cannot verify native process ownership; retry after it exits")
        scoped = any(re.search(r"(?:^| )" + re.escape(value) + r"(?: |$)", result.stdout)
                     for value in ["RUSTMAN_DEV_NATIVE=1", f"RUSTMAN_LOG_DIR={logs}"])
        if executable == str(alias) or scoped:
            raise SystemExit("Quit the isolated Rustman Development app before rebuilding for acceptance")


if __name__ == "__main__":
    main()
