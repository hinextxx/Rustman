#!/usr/bin/env python3
"""Hold one authorized official loopback Redis peer; UI evidence remains separate."""
import importlib.util
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import time

from peer_tools import interrupted, stop, verify_released


def main():
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    volume = Path(os.environ["RUSTMAN_WORK_DIR"]).resolve()
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    if target != volume / "target" or volume not in root.parents or target in root.parents:
        raise RuntimeError("Source paths.sh and use the approved shared target and acceptance roots")
    spec = importlib.util.spec_from_file_location("redis_peer", Path(__file__).with_name("qualify-redis-peer.py"))
    peer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(peer)
    run = Path(tempfile.mkdtemp(prefix="redis-pubsub-native-", dir=root))
    report = {"scope": "Official Redis fixture lifecycle, not native UI acceptance", "status": "pending"}
    server = None
    port = None
    try:
        binary = peer.prepare(root, False)
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        server = peer.start(binary, run, "server", port)
        report.update(endpoint=f"redis://127.0.0.1:{port}/0", pid=server.pid,
                      version=peer.VERSION, source_commit=peer.COMMIT, archive_sha256=peer.SHA256)
        (run / "native-ready.json").write_text(json.dumps(report, indent=2) + "\n")
        print(run, flush=True)
        print(report["endpoint"], flush=True)
        deadline = time.monotonic() + 2400
        while not (run / "stop-native").exists():
            if server.poll() is not None:
                raise RuntimeError("Owned Redis peer exited before acceptance cleanup")
            if time.monotonic() >= deadline:
                raise RuntimeError("Native fixture deadline; UI acceptance may be incomplete")
            time.sleep(.2)
        sockets = subprocess.run(["lsof", "-nP", "-a", "-p", str(server.pid), "-iTCP", "-sTCP:ESTABLISHED"], capture_output=True, text=True)
        if sockets.returncode != 1 or sockets.stdout:
            raise RuntimeError("Native acceptance left established Redis client connections")
        report.update(status="passed", established_clients_after_native=0)
    except BaseException as error:
        report.update(status="interrupted" if isinstance(error, KeyboardInterrupt) else "failed", error=str(error))
        raise
    finally:
        stop(server)
        report["owned_child_stopped"] = server is None or server.poll() is not None
        if port:
            try:
                verify_released(port)
                report["listener_rebind"] = "passed"
            except OSError as error:
                report.update(status="cleanup-failed", listener_rebind=str(error))
        (run / "result.json").write_text(json.dumps(report, indent=2) + "\n")
        print(run, flush=True)
    if report["status"] != "passed":
        raise RuntimeError("Native fixture cleanup did not pass")


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, interrupted)
    main()
