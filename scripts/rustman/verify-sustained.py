#!/usr/bin/env python3
"""Run three 10-minute application workloads offline on Apple Silicon.

    source scripts/rustman/paths.sh
    python3 -B scripts/rustman/verify-sustained.py [--quick | --stress]

Requires the archives cached by qualify-nats-peer.py and qualify-redis-peer.py.
The WebSocket echo and MQTT broker are Rustman loopback fixtures. Only the
adapter process is sampled for RSS, excluding the GUI, peers and storage workers.
"""
import argparse
from collections import defaultdict
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import signal
import socket
from statistics import median
import subprocess
import tempfile
import time

from peer_tools import interrupted, run_logged, stop, verify_released


def fixture(name):
    script = Path(__file__).with_name(f"qualify-{name}-peer.py")
    spec = importlib.util.spec_from_file_location(name, script)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def build(run):
    repo = Path(__file__).resolve().parents[2]
    for name, args in (
        ("storage", ["--manifest-path", "rustman-storage/Cargo.toml", "--bin", "rustman-storaged"]),
        ("sim", ["--manifest-path", "rustman-core/Cargo.toml", "-p", "rustman-sim", "--bin", "rustman-sim"]),
        ("probe", ["--example", "sustained_reception"]),
    ):
        run_logged(["cargo", "build", "--locked", "--offline", *args],
                   run / f"build-{name}.log", timeout=1200, cwd=repo)


def reserve_ports():
    with socket.socket() as nats, socket.socket() as redis:
        nats.bind(("127.0.0.1", 0))
        redis.bind(("127.0.0.1", 0))
        return {"nats": nats.getsockname()[1], "redis": redis.getsockname()[1]}


def workers_exited(group):
    # The probe starts a new session. Signal zero checks its own process group
    # without enumerating other users' processes or signaling any of them.
    for _ in range(40):
        try:
            os.killpg(group, 0)
        except ProcessLookupError:
            return True
        time.sleep(.1)
    return False


def monitor(probe, run, spec, peers, start):
    began = time.monotonic()
    deadline = began + (spec["seconds"] + spec["idle"] + 50) * spec["cycles"] + spec["idle"] + 45
    epoch, sample_at = 0, began + .5
    rss = defaultdict(list)
    with (run / "rss.csv").open("w") as log:
        print("elapsed_s,phase,adapter_rss_kib", file=log)
        while probe.poll() is None:
            now = time.monotonic()
            if now > deadline:
                raise TimeoutError("Sustained reception deadline")
            if now >= sample_at:
                phase_path = run / "phase"
                phase = phase_path.read_text() if phase_path.exists() else "baseline"
                reading = subprocess.run(["ps", "-p", str(probe.pid), "-o", "rss="],
                                         timeout=5, text=True, capture_output=True)
                if reading.returncode and probe.poll() is not None:
                    break
                reading.check_returncode()
                if phase and reading.stdout.strip():
                    kib = int(reading.stdout)
                    print(f"{now - began:.3f},{phase},{kib}", file=log, flush=True)
                    rss[phase].append(kib)
                sample_at = now + 1
            for name, process in list(peers.items()):
                if process.poll() is not None:
                    raise RuntimeError(f"Unexpected {name} exit during epoch {epoch}")
                if (run / f"{name}-stop-{epoch}").exists():
                    # Both clients verify the lost peer and retire the old session.
                    stop(process)
                    verify_released(spec[name])
                    del peers[name]
            if not peers and epoch + 1 < spec["cycles"] * 2:
                epoch += 1
                start(epoch)
            time.sleep(.1)
    if probe.wait(timeout=5):
        raise RuntimeError(f"Adapter exercise failed. See {run / 'probe.log'}")
    if peers or epoch != spec["cycles"] * 2 - 1 or not workers_exited(probe.pid):
        raise RuntimeError("Incomplete cleanup")
    for index in range(epoch + 1):
        for port in (run / f"ports-{index}").read_text().split():
            verify_released(int(port))
        if f"load-{index}" not in rss or (index % 2 and f"idle-{index}" not in rss):
            raise RuntimeError(f"Missing RSS samples for epoch {index}")
    if not rss.get("baseline"):
        raise RuntimeError("Missing baseline RSS samples")
    return {key: dict(peak=max(values), median=median(values), final=values[-1], samples=len(values))
            for key, values in rss.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--quick", action="store_true", help="12-second fixture check")
    modes.add_argument("--stress", action="store_true", help="One minute at 10 ms intervals")
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, interrupted)
    volume = Path(os.environ["RUSTMAN_WORK_DIR"]).resolve()
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    if target != volume / "target" or volume not in root.parents or target in root.parents or target == root:
        raise RuntimeError("Use the shared development target and isolated acceptance directory")
    root.mkdir(parents=True, exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix="sustained-", dir=root))
    print(run, flush=True)
    build(run)
    nats, redis = fixture("nats"), fixture("redis")
    cache = volume / "acceptance"
    nats_bin = nats.server_binary(cache, False)
    redis_bin = redis.prepare(cache, False)
    if args.quick:
        spec = dict(cycles=1, seconds=12, idle=2, interval_ms=100)
    elif args.stress:
        spec = dict(cycles=1, seconds=60, idle=5, interval_ms=10)
    else:
        spec = dict(cycles=3, seconds=600, idle=15, interval_ms=100)
    spec.update(reserve_ports())
    (run / "fixture.json").write_text(json.dumps(spec))
    peers = {}

    def start(epoch):
        peers["nats"], _ = nats.start(nats_bin, run, f"nats-{epoch}", spec["nats"])
        peers["redis"] = redis.start(redis_bin, run, f"redis-{epoch}", spec["redis"])
        (run / f"redis-pid-{epoch}").write_text(str(peers["redis"].pid))
        (run / f"ready-{epoch}").touch()
        print(f"Peer generation {epoch} ready", flush=True)

    binary = target / "debug/examples/sustained_reception"
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    env = dict(os.environ, RUSTMAN_SIM_WORKER=str(target / "debug/rustman-sim"),
               RUSTMAN_GUI_STORAGE_DIR=str(run / "workspace"), RUSTMAN_LOG_DIR=str(run))
    probe = None
    try:
        start(0)
        with (run / "probe.log").open("w") as log:
            probe = subprocess.Popen([str(binary), str(run)], env=env, cwd=run,
                                     stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        rss = monitor(probe, run, spec, peers, start)
    finally:
        stop(probe)
        for peer in peers.values():
            stop(peer)
    workload = json.loads((run / "workload.json").read_text())
    result = dict(workload=workload, adapter_rss_kib=rss, probe_sha256=digest,
                  nats=nats.VERSION, redis=redis.VERSION, workers_exited=True, listeners_released=True)
    (run / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"Passed. See {run / 'result.json'}")


if __name__ == "__main__":
    main()
