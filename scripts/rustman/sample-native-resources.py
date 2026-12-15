#!/usr/bin/env python3
"""Observe bounded OS resource samples for the isolated, current native app."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import subprocess
import tempfile
import time


def process_rows():
    output = subprocess.check_output(
        ["ps", "-ww", "-axo", "pid=,ppid=,rss=,%cpu=,comm="], text=True
    )
    rows = {}
    for line in output.splitlines():
        pid, parent, rss, cpu, command = line.strip().split(None, 4)
        rows[int(pid)] = {
            "pid": int(pid), "parent": int(parent), "rss_kib": int(rss),
            "cpu_percent": float(cpu), "command": command,
        }
    return rows


def verify_owner(root, desktop):
    native = root / "dev-native"
    identity = json.loads((native / "build-identity.json").read_text())
    bundle = native / "Rustman Development.app"
    alias = bundle / "Contents/MacOS/RustmanDevelopment"
    values = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())["LSEnvironment"]
    workspace = Path(values["RUSTMAN_GUI_STORAGE_DIR"]).resolve()
    if root not in workspace.parents or not (workspace / ".rustman-dev-native").is_file():
        raise SystemExit("Refusing an unmarked or non-isolated workspace")
    if identity["profile"] != "dev" or identity["features"] != "default":
        raise SystemExit("Expected the current default development build")
    if alias.resolve() != desktop or Path(identity["executable"]).resolve() != desktop:
        raise SystemExit("Native bundle must reference the single shared executable")
    digest = hashlib.sha256()
    with desktop.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    if digest.hexdigest() != identity["sha256"] or Path(identity["workspace"]).resolve() != workspace:
        raise SystemExit("Build or workspace identity changed; prepare native acceptance first")
    owners = []
    for pid, row in process_rows().items():
        if row["command"] not in {str(alias), str(desktop)}:
            continue
        environment = subprocess.run(
            ["ps", "eww", "-p", str(pid), "-o", "command="],
            capture_output=True, text=True, check=False,
        )
        expected = ["RUSTMAN_DEV_NATIVE=1", f"RUSTMAN_GUI_STORAGE_DIR={workspace}"]
        if environment.returncode == 0 and all(
            re.search(r"(?:^| )" + re.escape(value) + r"(?: |$)", environment.stdout)
            for value in expected
        ):
            owners.append(pid)
    if len(owners) != 1:
        raise SystemExit("Expected exactly one verified isolated Rustman process")
    return owners[0], identity


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=180)
    parser.add_argument("--interval", type=int, default=3)
    args = parser.parse_args()
    if platform.system() != "Darwin" or not 30 <= args.seconds <= 600 or not 1 <= args.interval <= 10:
        parser.error("Requires macOS, 30-600 seconds and a 1-10 second interval")
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    desktop = (Path(os.environ["CARGO_TARGET_DIR"]) / "debug/rustman").resolve()
    owner, identity = verify_owner(root, desktop)
    executables = {str(desktop), str(root / "dev-native/Rustman Development.app/Contents/MacOS/RustmanDevelopment")}
    destination = Path(tempfile.mkdtemp(prefix="native-resources-", dir=root))
    (destination / "context.json").write_text(json.dumps({
        "build": identity, "owner_pid": owner, "system": platform.platform(),
        "machine": platform.machine(), "cpu_count": os.cpu_count(),
        "started_utc": datetime.now(timezone.utc).isoformat(),
        "duration_seconds": args.seconds, "interval_seconds": args.interval,
        "scope": "Desktop and descendants; RSS is not private memory. OS threads are not async tasks.",
        "acceptance": "Observations only; no automatic plateau pass or external-device qualification.",
    }, indent=2) + "\n")
    print(f"Sampling isolated PID {owner}: {destination}", flush=True)
    start = time.monotonic()
    with (destination / "samples.jsonl").open("w") as output:
        while time.monotonic() - start <= args.seconds:
            rows = process_rows()
            members = {owner} if owner in rows and rows[owner]["command"] in executables else set()
            while True:
                children = {pid for pid, row in rows.items() if row["parent"] in members}
                if children <= members:
                    break
                members |= children
            sample = []
            for pid in sorted(members):
                row = rows[pid]
                # macOS ps -M emits one header and one row per native thread.
                threads = subprocess.run(
                    ["ps", "-M", "-p", str(pid)], capture_output=True, text=True, check=False
                )
                row["os_threads"] = max(0, len(threads.stdout.splitlines()) - 1) if threads.returncode == 0 else None
                row["command"] = Path(row["command"]).name
                sample.append(row)
            output.write(json.dumps({"elapsed_seconds": round(time.monotonic() - start, 3), "processes": sample}) + "\n")
            output.flush()
            if not members:
                print("Isolated desktop exited; sampling stopped", flush=True)
                break
            time.sleep(min(args.interval, max(0, args.seconds - (time.monotonic() - start))))
    print(f"Resource observations complete: {destination}", flush=True)


if __name__ == "__main__":
    main()
