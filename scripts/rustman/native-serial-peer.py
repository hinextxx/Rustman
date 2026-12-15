#!/usr/bin/env python3
"""Finite socat peer for manual native byte-stream presentation acceptance."""
import json
import os
from pathlib import Path
import select
import shutil
import subprocess
import tempfile
import time


def main():
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    directory = Path(tempfile.mkdtemp(prefix="native-serial-view-", dir=root))
    client, server = directory / "client", directory / "peer"
    socat = shutil.which("socat")
    if not socat:
        raise SystemExit("Install socat before running virtual serial acceptance")
    descriptor = None
    with (directory / "socat.log").open("wb") as log:
        child = subprocess.Popen(
            [socat, "-d", "-d", f"pty,raw,echo=0,link={client}",
             f"pty,raw,echo=0,link={server}"], stdout=log, stderr=log,
        )
        try:
            ready = time.monotonic() + 5
            while not server.exists() or not client.exists():
                if child.poll() is not None or time.monotonic() > ready:
                    raise RuntimeError("Socat did not create the owned PTYs")
                time.sleep(0.05)
            descriptor = os.open(server, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
            print(json.dumps({"client": str(client), "socat_pid": child.pid}), flush=True)
            deadline, buffer, replies = time.monotonic() + 900, bytearray(), 0
            while time.monotonic() < deadline and child.poll() is None:
                if not select.select([descriptor], [], [], 0.25)[0]:
                    continue
                chunk = os.read(descriptor, 256)
                if not chunk:
                    break
                print(f"RX {chunk.hex()}", flush=True)
                buffer.extend(chunk)
                if len(buffer) > 1024:
                    raise RuntimeError("Native fixture command exceeded 1024 bytes")
                while b"\n" in buffer:
                    command, _, buffer = buffer.partition(b"\n")
                    if command == b"finish":
                        return
                    if command != b"serial-check":
                        raise RuntimeError("Expected serial-check or finish followed by LF")
                    replies += 1
                    if replies > 4:
                        raise RuntimeError("Native fixture allows at most four replies")
                    # Delimiter and trailing partial frame deliberately cross OS writes.
                    for part in [b"serial-first", b"\nserial-", b"second\nTAIL"]:
                        os.write(descriptor, part)
                        time.sleep(0.1)
                    print(f"REPLIED run={replies} bytes=31", flush=True)
        finally:
            if descriptor is not None:
                os.close(descriptor)
            if child.poll() is None:
                child.terminate()
            try:
                child.wait(timeout=3)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            print(f"CLOSED socat_pid={child.pid} returncode={child.returncode}", flush=True)


if __name__ == "__main__":
    main()
