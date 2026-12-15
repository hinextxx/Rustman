#!/usr/bin/env python3
"""Qualify unchanged async-nats against an authorized, isolated official server.

Source paths.sh first. This finite fixture does not install system tools, change
product dependencies, create an embedded broker or claim native GUI acceptance.
"""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import signal
import subprocess
import tarfile
import tempfile
import time
import urllib.request
from urllib.parse import urlparse

from upstream_graph import inspect_active_graph, verify_registry_sources
from peer_tools import desktop_runtime_pins, interrupted, run_logged, stop, verify_released

VERSION = "2.15.1"
ARCHIVE = "nats-server-v2.15.1-darwin-arm64.tar.gz"
SHA256 = "ed0fe39222ec2e317c4d0e1a9cdc16c63ec523d94f9355d24a902a4db2655ffd"
URL = f"https://github.com/nats-io/nats-server/releases/download/v{VERSION}/{ARCHIVE}"
VOLUME = Path(os.environ["RUSTMAN_WORK_DIR"]).resolve()


def server_binary(root, download):
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise RuntimeError("This pinned official fixture is qualified only for macOS ARM64")
    tools = root / "official-servers" / f"nats-{VERSION}"
    tools.mkdir(parents=True, exist_ok=True)
    archive = tools / ARCHIVE
    if not archive.exists():
        if not download:
            raise RuntimeError("Official archive missing; use --download only with authorization")
        with urllib.request.urlopen(URL, timeout=60) as response:
            data = response.read(32 * 1024 * 1024 + 1)
        if len(data) > 32 * 1024 * 1024 or hashlib.sha256(data).hexdigest() != SHA256:
            raise RuntimeError("Official archive size/digest mismatch")
        archive.write_bytes(data)
    data = archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise RuntimeError("Cached official archive digest mismatch")
    # Extract only the verified regular executable, never archive paths or links.
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as packed:
        member = packed.getmember(f"nats-server-v{VERSION}-darwin-arm64/nats-server")
        if not member.isfile() or member.size > 64 * 1024 * 1024:
            raise RuntimeError("Invalid official executable member")
        binary = tools / "nats-server"
        expected = packed.extractfile(member).read()
        if binary.exists():
            if binary.is_symlink() or binary.read_bytes() != expected:
                raise RuntimeError("Cached official executable differs from the verified archive")
            return binary
        # Never rewrite a running signed executable's inode on macOS. Separate
        # native and finite fixtures reuse the verified bytes without mutation.
        with tempfile.NamedTemporaryFile(dir=tools, prefix="nats-install-", delete=False) as stream:
            temporary = Path(stream.name)
            stream.write(expected)
        try:
            temporary.chmod(0o755)
            temporary.replace(binary)
        finally:
            temporary.unlink(missing_ok=True)
    return binary


def start(binary, run, label, port=-1, extra=""):
    directory = run / label
    directory.mkdir()
    config = directory / "server.conf"
    config.write_text(f'host: "127.0.0.1"\nport: {port}\nmax_payload: 16384\n'
                      f'ports_file_dir: {json.dumps(str(directory))}\n' + extra)
    log = (directory / "server.log").open("w")
    process = subprocess.Popen([str(binary), "-c", str(config)], stdout=log, stderr=subprocess.STDOUT)
    log.close()
    try:
        ports_file = directory / f"nats-server_{process.pid}.ports"
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            if process.poll() is not None:
                raise RuntimeError(f"Official server exited ({process.returncode}); see {directory}")
            if ports_file.exists():
                try:
                    ports = json.loads(ports_file.read_text())
                except json.JSONDecodeError:
                    time.sleep(.05)
                    continue
                clients = ports.get("nats", [])
                if len(clients) != 1:
                    raise RuntimeError(f"Unexpected server listeners: {ports}")
                endpoint = clients[0]
                address = urlparse(endpoint)
                if address.hostname != "127.0.0.1" or not address.port:
                    raise RuntimeError("Server must bind IPv4 loopback only")
                return process, endpoint
            time.sleep(.05)
        raise RuntimeError("Official server readiness deadline")
    except BaseException:
        stop(process)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--download", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--adapter", action="store_true", help="Exercise Rustman's owned transport port with the normal desktop dependency graph")
    mode.add_argument("--application", action="store_true", help="Exercise the application owner and real Turso persistence")
    mode.add_argument("--jetstream", action="store_true", help="Qualify bounded upstream JetStream operations; provisioning is fixture-only")
    mode.add_argument("--jetstream-application", action="store_true", help="Exercise owned JetStream transport and application lifecycle against fixture-provisioned resources")
    mode.add_argument("--jetstream-native", action="store_true", help="Hold fixture-provisioned loopback resources until stop-native; UI evidence is separate")
    args = parser.parse_args()
    jetstream = args.jetstream or args.jetstream_application or args.jetstream_native
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    if target != VOLUME / "target" or VOLUME not in root.parents or target in root.parents:
        raise RuntimeError("Use paths.sh and the single approved target/acceptance roots")
    root.mkdir(parents=True, exist_ok=True)
    prefix = "nats-jetstream-native-" if args.jetstream_native else "nats-jetstream-owned-" if args.jetstream_application else "nats-jetstream-peer-" if jetstream else "nats-application-peer-" if args.application else "nats-adapter-peer-" if args.adapter else "nats-core-peer-"
    run = Path(tempfile.mkdtemp(prefix=prefix, dir=root))
    binary = server_binary(root, args.download)
    manifest = run / "Cargo.toml"
    (run / "src").mkdir()
    fixture = "nats_jetstream_qualification.rs" if jetstream else "nats_qualification.rs"
    package = "rustman-nats-jetstream-qualification" if jetstream else "rustman-nats-qualification"
    (run / "src/main.rs").write_bytes((Path(__file__).parent / "fixtures" / fixture).read_bytes())
    pins = desktop_runtime_pins()
    manifest.write_text('''[package]
name = "rustman-nats-qualification"
version = "0.0.0"
edition = "2021"
publish = false
[workspace]
[dependencies]
async-nats = { version = "=0.50.0", default-features = false, features = ["jetstream", "nkeys"] }
tokio = { version = "TOKIO_PIN", default-features = false, features = ["rt-multi-thread", "macros", "time"] }
tokio-util = { version = "TOKIO_UTIL_PIN", default-features = false }
futures-util = "=0.3.32"
serde_json = "=1.0.151"
rustls = { version = "=0.23.36", default-features = false, features = ["std", "tls12"] }
tokio-rustls = { version = "=0.26.4", default-features = false, features = ["tls12"] }
rustls-graviola = "=0.4.0"
'''.replace("TOKIO_PIN", pins["tokio"]).replace("TOKIO_UTIL_PIN", pins["tokio-util"]).replace("rustman-nats-qualification", package))
    report = {"source": URL, "archive_sha256": SHA256, "version": VERSION,
              "scope": "Official loopback peer; not product or external-device qualification",
              "probe_source_sha256": hashlib.sha256((run / "src/main.rs").read_bytes()).hexdigest()}
    server = probe = restarted = None
    endpoint = None
    try:
        host = next(line.split(": ", 1)[1] for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines() if line.startswith("host: "))
        metadata = subprocess.check_output(["cargo", "metadata", "--offline", "--format-version", "1",
            "--filter-platform", host, "--manifest-path", str(manifest)], text=True)
        (run / "metadata.json").write_text(metadata)
        graph = inspect_active_graph(json.loads(metadata), manifest, host, run)
        if graph["native_paths"]:
            raise RuntimeError("Candidate selected unqualified native dependency paths")
        report["verified_registry_sources"] = verify_registry_sources(graph["resolved_normal_build"])
        if jetstream:
            run_logged(["cargo", "clippy", "--locked", "--offline", "--manifest-path", str(manifest), "--", "-D", "warnings"], run / "fixture-clippy.log")
            run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(manifest)], run / "fixture-build.log")
        if args.adapter or args.application or args.jetstream_application:
            source = Path(__file__).resolve().parents[2]
            example = "nats_jetstream_acceptance" if args.jetstream_application else "nats_application_acceptance" if args.application else "nats_adapter_acceptance"
            if args.application or args.jetstream_application:
                run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(source / "rustman-storage/Cargo.toml"),
                            "--bin", "rustman-storaged"], run / "storage-build.log")
            run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(source / "Cargo.toml"),
                        "--example", example], run / "build.log")
            executable = target / "debug/examples" / example
            report["scope"] = ("NATS application ownership and real Turso persistence against official peer" if args.application else "Owned NATS transport port against official peer") + "; not native GUI or TLS qualification"
            if args.jetstream_application:
                run_logged(["cargo", "clippy", "--locked", "--offline", "--manifest-path", str(source / "Cargo.toml"), "--example", example, "--", "-D", "warnings"], run / "clippy.log")
                report["scope"] = "Owned JetStream transport, application preparation and real Turso persistence; not native GUI acceptance"
            report["owned_source_sha256"] = {
                str(path.relative_to(source)): hashlib.sha256(path.read_bytes()).hexdigest()
                for path in [source / f"examples/{example}.rs", source / "Cargo.lock",
                             source / "rustman-core/crates/rustman-protocol-api/src/nats.rs",
                             source / "rustman-core/crates/rustman-application/src/nats.rs",
                             source / "rustman-core/crates/rustman-application/src/nats/owner.rs",
                             *([source / "rustman-core/crates/rustman-application/src/nats/jetstream.rs"] if args.jetstream_application else []),
                             source / "rustman-core/crates/rustman-domain/src/request/nats.rs",
                             *sorted((source / "rustman-core/crates/rustman-network/src/nats").glob("*.rs"))]
            }
        else:
            if not jetstream:
                run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(manifest)], run / "build.log")
            executable = target / "debug" / package
        extra = ('jetstream {store_dir:' + json.dumps(str(run / "jetstream-data"))
                 + ',max_memory_store:16777216,max_file_store:16777216}\n') if jetstream else ""
        server, endpoint = start(binary, run, "initial", extra=extra)
        report["endpoint"] = endpoint
        if args.jetstream_application or args.jetstream_native:
            provision = "provision-native" if args.jetstream_native else "provision-owned"
            run_logged([str(target / "debug" / package), endpoint, str(run), provision], run / "provision.log", timeout=20)
        if args.jetstream_native:
            report["scope"] = "Official loopback fixture lifecycle only; native UI evidence is recorded separately"
            (run / "native-ready.json").write_text(json.dumps({"endpoint": endpoint, "pid": server.pid, "stream": "RUSTMAN_OWNED", "consumer": "reader", "subject": "rustman.owned.js.data"}, indent=2))
            print(run, flush=True)
            deadline = time.monotonic() + 2400
            while not (run / "stop-native").exists():
                if time.monotonic() > deadline or server.poll() is not None:
                    raise RuntimeError("Native fixture deadline or early peer exit")
                time.sleep(.25)
        else:
            with (run / "probe.log").open("w") as output:
                probe = subprocess.Popen([str(executable), endpoint, str(run)], stdout=output, stderr=subprocess.STDOUT)
            deadline = time.monotonic() + 55
            while probe.poll() is None and time.monotonic() < deadline:
                if (run / "stop-peer").exists() and restarted is None:
                    stop(server)
                    restarted, same_endpoint = start(binary, run, "restarted", urlparse(endpoint).port)
                    if same_endpoint != endpoint:
                        raise RuntimeError("Restarted peer changed endpoint")
                    (run / "peer-restarted").write_text("ready\n")
                time.sleep(.025)
            if probe.poll() is None:
                raise RuntimeError("Finite probe deadline")
            if probe.returncode:
                raise RuntimeError(f"Wire qualification failed; see {run / 'probe.log'}")
            report["wire"] = json.loads((run / "wire.json").read_text())
        if jetstream:
            sockets = subprocess.run(["lsof", "-nP", "-a", "-p", str(server.pid), "-iTCP", "-sTCP:ESTABLISHED"], capture_output=True, text=True)
            if sockets.returncode != 1 or sockets.stdout:
                raise RuntimeError("JetStream probe left a client socket behind")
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
        if endpoint:
            try:
                verify_released(urlparse(endpoint).port)
                report["listener_rebind"] = "passed"
            except OSError as error:
                report["listener_rebind"] = str(error)
                report["status"] = "cleanup-failed"
        (run / "result.json").write_text(json.dumps(report, indent=2) + "\n")
        print(run)
    if report["status"] != "passed":
        raise RuntimeError("Qualification did not pass cleanup")


if __name__ == "__main__":
    # Allow normal terminal termination to execute the owned-child cleanup.
    signal.signal(signal.SIGTERM, interrupted)
    main()
