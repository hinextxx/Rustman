#!/usr/bin/env python3
"""Finite official Redis qualification; no system install or product dependency.

Source paths.sh first. The maintained Redis 7.2 fixture covers basic RESP, not
new Redis 8 capabilities. Its C server is only an authorized acceptance peer.
"""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tarfile
import tempfile
import time
import urllib.request

from peer_tools import desktop_runtime_pins, interrupted, run_logged, stop, verify_released
from upstream_graph import inspect_active_graph, verify_registry_sources

VERSION = "7.2.16"
COMMIT = "335554f18caf7bbf6b0ac2b3548133d750f00a1b"
SHA256 = "6638fbe61f369eda764bda059c8f1b8f5f06caa31ac123fb8cabc74954f6e1b4"
URL = f"https://api.github.com/repos/redis/redis/tarball/{COMMIT}"
VOLUME = Path(os.environ["RUSTMAN_WORK_DIR"]).resolve()

# prefix, owned example, optional probe argument, receipt label
MODES = {
    "upstream": ("redis-core-peer-", None, None, "upstream candidate"),
    "pubsub": ("redis-pubsub-peer-", None, "pubsub", "upstream PubSub candidate"),
    "adapter": ("redis-read-peer-", "redis_read_acceptance", None, "read-only adapter"),
    "application": ("redis-application-peer-", "redis_application_acceptance", None, "read-only application"),
    "pubsub-adapter": ("redis-pubsub-owned-", "redis_pubsub_acceptance", None, "PubSub adapter"),
    "pubsub-application": ("redis-pubsub-application-", "redis_pubsub_acceptance", "application", "PubSub application"),
    "publish-adapter": ("redis-publish-owned-", "redis_pubsub_acceptance", "publication", "publish adapter"),
    "publish-application": ("redis-publish-application-", "redis_pubsub_acceptance", "publication-application", "publish application"),
    "write-adapter": ("redis-write-owned-", "redis_pubsub_acceptance", "write", "single-key write adapter"),
    "write-application": ("redis-write-application-", "redis_pubsub_acceptance", "write-application", "reviewed single-key write application"),
}


def prepare(root, download, *, tls=False):
    tools = root / "official-servers" / f"redis-{VERSION}"
    tools.mkdir(parents=True, exist_ok=True)
    archive = tools / "official-github-source.tar.gz"
    if not archive.exists():
        if not download:
            raise RuntimeError("Official archive missing; use --download only with authorization")
        with urllib.request.urlopen(URL, timeout=60) as response:
            data = response.read(32 * 1024 * 1024 + 1)
        if len(data) > 32 * 1024 * 1024 or hashlib.sha256(data).hexdigest() != SHA256:
            raise RuntimeError("Pinned official source archive size/digest mismatch")
        archive.write_bytes(data)
    data = archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise RuntimeError("Cached official source archive digest mismatch")
    if tls:
        # Keep the TLS-enabled official peer independent of the plaintext
        # qualification binary, which can be running during a soak.
        tools = tools.with_name(f"redis-{VERSION}-tls")
        tools.mkdir(parents=True, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as packed:
        members = packed.getmembers()
        prefix = f"redis-redis-{COMMIT[:7]}"
        if sum(member.size for member in members) > 200 * 1024 * 1024:
            raise RuntimeError("Oversized source archive")
        for member in members:
            path = Path(member.name)
            if path.is_absolute() or ".." in path.parts or path.parts[0] != prefix or not (member.isfile() or member.isdir()):
                raise RuntimeError("Invalid official source archive entry")
        source = tools / prefix
        if not source.exists():
            packed.extractall(tools)
        else:
            # Building creates extra files; original upstream files stay exact.
            for member in members:
                if member.isfile() and (tools / member.name).read_bytes() != packed.extractfile(member).read():
                    raise RuntimeError(f"Changed official source: {member.name}")
    build = ["make", "-j4", "MALLOC=libc", "BUILD_TLS=yes" if tls else "BUILD_TLS=no"]
    if tls and os.environ.get("OPENSSL_PREFIX"):
        build.append("OPENSSL_PREFIX=" + os.environ["OPENSSL_PREFIX"])
    run_logged([*build, "redis-server"],
               tools / "build.log", timeout=300, cwd=source)
    return source / "src/redis-server"


def start(binary, run, label, port):
    directory = run / label
    directory.mkdir()
    config = directory / "redis.conf"
    config.write_text(f'bind 127.0.0.1\nport {port}\nprotected-mode yes\ndaemonize no\n'
                      f'save ""\nappendonly no\ndir {json.dumps(str(directory))}\n'
                      'maxmemory 32mb\nmaxmemory-policy noeviction\nmaxclients 16\n')
    log_path = directory / "server.log"
    with log_path.open("w") as log:
        process = subprocess.Popen([str(binary), str(config)], stdout=log, stderr=subprocess.STDOUT)
    try:
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            if process.poll() is not None:
                raise RuntimeError(f"Owned Redis fixture exited; see {log_path}")
            if "Ready to accept connections" in log_path.read_text():
                return process
            time.sleep(.05)
        raise RuntimeError("Redis readiness deadline")
    except BaseException:
        stop(process)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--download", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    for name, (_, _, _, label) in MODES.items():
        if name != "upstream":
            mode.add_argument(f"--{name}", action="store_const", dest="mode", const=name, help=f"Qualify {label}")
    parser.set_defaults(mode="upstream")
    args = parser.parse_args()
    prefix, example, probe_argument, label = MODES[args.mode]
    pubsub_suite = example == "redis_pubsub_acceptance"
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    if target != VOLUME / "target" or VOLUME not in root.parents or target in root.parents:
        raise RuntimeError("Use paths.sh and the single approved target/acceptance roots")
    root.mkdir(parents=True, exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix=prefix, dir=root))
    binary = prepare(root, args.download)
    manifest = run / "Cargo.toml"
    (run / "src").mkdir()
    (run / "src/main.rs").write_bytes((Path(__file__).parent / "fixtures/redis_qualification.rs").read_bytes())
    (run / "src/redis_pubsub_qualification.rs").write_bytes((Path(__file__).parent / "fixtures/redis_pubsub_qualification.rs").read_bytes())
    pins = desktop_runtime_pins()
    manifest.write_text('''[package]
name = "rustman-redis-qualification"
version = "0.0.0"
edition = "2021"
publish = false
[workspace]
[dependencies]
redis = { version = "=1.7.1", default-features = false, features = ["tokio-rustls-comp", "tls-rustls-webpki-roots"] }
tokio = { version = "TOKIO_PIN", default-features = false, features = ["rt-multi-thread", "macros", "net", "time"] }
tokio-util = { version = "TOKIO_UTIL_PIN", default-features = false }
serde_json = "=1.0.151"
rustls = { version = "=0.23.36", default-features = false, features = ["std", "tls12"] }
tokio-rustls = { version = "=0.26.4", default-features = false, features = ["tls12"] }
rustls-graviola = "=0.4.0"
'''.replace("TOKIO_PIN", pins["tokio"]).replace("TOKIO_UTIL_PIN", pins["tokio-util"]))
    report = {"source": URL, "commit": COMMIT, "archive_sha256": SHA256, "version": VERSION, "mode": args.mode,
              "scope": "Official loopback peer; candidate runtime, not product or native GUI qualification",
              "probe_source_sha256": hashlib.sha256((run / "src/main.rs").read_bytes()).hexdigest(),
              "pubsub_source_sha256": hashlib.sha256((run / "src/redis_pubsub_qualification.rs").read_bytes()).hexdigest()}
    server = restarted = probe = None
    port = None
    try:
        host = next(line.split(": ", 1)[1] for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines() if line.startswith("host: "))
        metadata = subprocess.check_output(["cargo", "metadata", "--offline", "--format-version", "1",
            "--filter-platform", host, "--manifest-path", str(manifest)], text=True)
        (run / "metadata.json").write_text(metadata)
        graph = inspect_active_graph(json.loads(metadata), manifest, host, run)
        if graph["native_paths"]:
            raise RuntimeError("Candidate selected unqualified native dependency paths")
        report["verified_registry_sources"] = verify_registry_sources(graph["resolved_normal_build"])
        if example:
            source = Path(__file__).resolve().parents[2]
            if pubsub_suite:
                run_logged(["cargo", "clippy", "--locked", "--offline", "--manifest-path", str(source / "Cargo.toml"),
                            "--example", example, "--", "-D", "warnings"], run / "clippy.log")
            run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(source / "Cargo.toml"),
                        "--example", example], run / "build.log")
            executable = target / f"debug/examples/{example}"
            report["scope"] = f"Owned Redis {label} against official peer; not GUI, TLS or auth qualification"
            report["owned_source_sha256"] = {
                str(path.relative_to(source)): hashlib.sha256(path.read_bytes()).hexdigest()
                for path in [source / f"examples/{example}.rs", source / "Cargo.lock",
                             source / "rustman-core/crates/rustman-protocol-api/src/redis.rs",
                             *sorted((source / "rustman-core/crates/rustman-protocol-api/src/redis").rglob("*.rs")),
                             *sorted((source / "rustman-core/crates/rustman-network/src/redis").rglob("*.rs")),
                             source / "rustman-core/crates/rustman-domain/src/request/redis.rs",
                             source / "rustman-core/crates/rustman-application/src/redis.rs",
                             *sorted((source / "rustman-core/crates/rustman-application/src/redis").glob("*.rs"))]
            }
            if pubsub_suite:
                for name in ["redis_pubsub_application.rs", "redis_pubsub_draft.rs", "redis_publish_acceptance.rs", "redis_publish_application.rs", "redis_write_acceptance.rs", "redis_write_application.rs", "redis_write_native.rs", "redis_resources.rs"]:
                    helper = source / "examples/support" / name
                    report["owned_source_sha256"][str(helper.relative_to(source))] = hashlib.sha256(helper.read_bytes()).hexdigest()
        else:
            if args.mode == "pubsub":
                run_logged(["cargo", "clippy", "--locked", "--offline", "--manifest-path", str(manifest), "--", "-D", "warnings"], run / "clippy.log")
            run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(manifest)], run / "build.log")
            executable = target / "debug/rustman-redis-qualification"
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        # Redis cannot allocate an ephemeral TCP port itself. If this port is
        # raced, its child fails readiness. The probe also verifies INFO's PID.
        server = start(binary, run, "initial", port)
        endpoint = f"redis://127.0.0.1:{port}/0"
        report["endpoint"] = endpoint
        with (run / "probe.log").open("w") as output:
            probe = subprocess.Popen([str(executable), endpoint,
                str(run), str(server.pid), *([probe_argument] if probe_argument else [])], stdout=output, stderr=subprocess.STDOUT)
        deadline = time.monotonic() + 55
        while probe.poll() is None and time.monotonic() < deadline:
            if (run / "stop-peer").exists() and restarted is None:
                stop(server)
                restarted = start(binary, run, "restarted", port)
                (run / "peer-restarted").write_text("ready\n")
            time.sleep(.025)
        if probe.poll() is None:
            raise RuntimeError("Finite probe deadline")
        if probe.returncode:
            raise RuntimeError(f"Wire qualification failed; see {run / 'probe.log'}")
        report["wire"] = json.loads((run / "wire.json").read_text())
        if args.mode == "pubsub" or pubsub_suite:
            for child in [server, restarted]:
                if child is None or child.poll() is not None:
                    continue
                sockets = subprocess.run(["lsof", "-nP", "-a", "-p", str(child.pid), "-iTCP", "-sTCP:ESTABLISHED"], capture_output=True, text=True)
                if sockets.returncode != 1 or sockets.stdout:
                    raise RuntimeError("PubSub probe left an established client socket behind")
            report["established_clients_after_probe"] = 0
        report["status"] = "passed"
    except BaseException as error:
        report.update(status="interrupted" if isinstance(error, KeyboardInterrupt) else "failed", error=str(error))
        raise
    finally:
        stop(probe)
        stop(server)
        stop(restarted)
        report["owned_children_stopped"] = all(p is None or p.poll() is not None for p in [probe, server, restarted])
        if port:
            try:
                verify_released(port)
                report["listener_rebind"] = "passed"
            except OSError as error:
                report["listener_rebind"] = str(error)
                report["status"] = "cleanup-failed"
        (run / "result.json").write_text(json.dumps(report, indent=2) + "\n")
        print(run)
    if report["status"] != "passed":
        raise RuntimeError("Qualification did not pass cleanup")


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, interrupted)
    main()
