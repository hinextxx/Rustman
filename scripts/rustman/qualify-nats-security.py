#!/usr/bin/env python3
"""Finite NATS TLS/auth qualification using only the authorized official loopback peer."""
import hashlib
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time
from urllib.parse import urlparse

from peer_tools import desktop_runtime_pins, interrupted, run_logged, stop, verify_released
from upstream_graph import inspect_active_graph, verify_registry_sources


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--adapter", action="store_true", help="Exercise Rustman's owned secure transport port through the desktop graph")
    mode.add_argument("--application", action="store_true", help="Exercise scoped session credentials and guarded application lifetimes")
    mode.add_argument("--native", action="store_true", help="Hold isolated official peers until stop-native is written (40-minute maximum); not an automatic UI pass")
    args = parser.parse_args()
    source = Path(__file__).resolve().parents[2]
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    volume = Path(os.environ["RUSTMAN_WORK_DIR"]).resolve()
    if target != volume / "target" or volume not in root.parents or target in root.parents:
        raise RuntimeError("Source paths.sh and use the single approved target")
    spec = importlib.util.spec_from_file_location("nats_peer", source / "scripts/rustman/qualify-nats-peer.py")
    peer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(peer)
    run = Path(tempfile.mkdtemp(prefix="nats-security-native-" if args.native else "nats-security-application-" if args.application else "nats-security-adapter-" if args.adapter else "nats-security-peer-", dir=root))
    report = {"scope": "Upstream TLS/auth gate, not product or native GUI acceptance",
              "server_source": peer.URL, "server_sha256": peer.SHA256}
    servers, peers = [], {}
    try:
        binary = peer.server_binary(root, False)
        shutil.copytree(source / "rustman-core/crates/rustman-network/tests/fixtures/tls", run / "tls")
        fixture = source / "scripts/rustman/fixtures/nats_security_qualification.rs"
        (run / "src").mkdir()
        (run / "src/main.rs").write_bytes(fixture.read_bytes())
        report["probe_source_sha256"] = hashlib.sha256(fixture.read_bytes()).hexdigest()
        pins = desktop_runtime_pins()
        manifest = run / "Cargo.toml"
        manifest.write_text('''[package]
name = "rustman-nats-security-qualification"
version = "0.0.0"
edition = "2021"
publish = false
[workspace]
[dependencies]
async-nats = { version = "=0.50.0", default-features = false, features = ["jetstream", "nkeys"] }
nkeys = "=0.4.5"
tokio = { version = "TOKIO_PIN", default-features = false, features = ["rt-multi-thread", "macros", "time"] }
tokio-util = { version = "TOKIO_UTIL_PIN", default-features = false }
futures-util = "=0.3.32"
serde_json = "=1.0.151"
rustls = { version = "=0.23.36", default-features = false, features = ["std", "tls12"] }
tokio-rustls = { version = "=0.26.4", default-features = false, features = ["tls12"] }
rustls-graviola = "=0.4.0"
'''.replace("TOKIO_PIN", pins["tokio"]).replace("TOKIO_UTIL_PIN", pins["tokio-util"]))
        host = next(line.split(": ", 1)[1] for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines() if line.startswith("host: "))
        metadata = subprocess.check_output(["cargo", "metadata", "--offline", "--format-version", "1", "--filter-platform", host, "--manifest-path", str(manifest)], text=True)
        (run / "metadata.json").write_text(metadata)
        graph = inspect_active_graph(json.loads(metadata), manifest, host, run)
        if graph["native_paths"]:
            raise RuntimeError("Candidate selected unqualified native dependencies")
        report["verified_registry_sources"] = verify_registry_sources(graph["resolved_normal_build"])
        run_logged(["cargo", "clippy", "--locked", "--offline", "--manifest-path", str(manifest), "--", "-D", "warnings"], run / "clippy.log")
        run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(manifest)], run / "build.log")
        probe = target / "debug/rustman-nats-security-qualification"
        run_logged([str(probe), str(run), "--prepare"], run / "prepare.log", timeout=10)
        if args.adapter or args.application:
            example = "nats_application_security_acceptance" if args.application else "nats_security_acceptance"
            report["scope"] = ("Scoped NATS credentials and guarded application ownership" if args.application else "Owned TLS/auth adapter") + "; official loopback peers, not native GUI"
            paths = [source / f"examples/{example}.rs", source / "Cargo.lock",
                     source / "rustman-core/crates/rustman-protocol-api/src/nats.rs",
                     source / "rustman-core/crates/rustman-protocol-api/src/tls.rs",
                     source / "rustman-core/crates/rustman-network/src/http_tls.rs",
                     *sorted((source / "rustman-core/crates/rustman-network/src/nats").glob("*.rs"))]
            if args.application:
                run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(source / "rustman-storage/Cargo.toml"), "--bin", "rustman-storaged"], run / "storage-build.log")
                paths += [source / "rustman-core/crates/rustman-domain/src/request/nats_security.rs",
                          source / "rustman-core/crates/rustman-domain/src/request/nats.rs",
                          source / "rustman-core/crates/rustman-application/src/exchange.rs",
                          *sorted((source / "rustman-core/crates/rustman-application/src/nats").glob("*.rs"))]
            report["owned_source_sha256"] = {str(p.relative_to(source)): hashlib.sha256(p.read_bytes()).hexdigest() for p in paths}
            run_logged(["cargo", "clippy", "--locked", "--offline", "--manifest-path", str(source / "Cargo.toml"), "--example", example, "--", "-D", "warnings"], run / "owned-clippy.log")
            run_logged(["cargo", "build", "--locked", "--offline", "--manifest-path", str(source / "Cargo.toml"), "--example", example], run / "owned-build.log")
            probe = target / "debug/examples" / example
        public_key = (run / "user-public").read_text()
        labels = ["token", "user", "mtls", "nkey", "wrong-host", "expired", "plain"]
        if args.adapter or args.application or args.native:
            labels.append("anonymous")
        for label in labels:
            auth = ('authorization {users:[{user:"rustman",password:"disposable-password"}]}\n'
                    if label in ["user", "mtls"] else
                    f'authorization {{users:[{{nkey:{json.dumps(public_key)}}}]}}\n' if label == "nkey" else
                    '' if label == "anonymous" else 'authorization {token:"rustman-disposable-token"}\n')
            cert = label if label in ["wrong-host", "expired"] else "server"
            tls = "" if label == "plain" else (
                f'tls {{cert_file:{json.dumps(str(run / "tls" / (cert + ".pem")))}, '
                f'key_file:{json.dumps(str(run / "tls" / (cert + "-key.pem")))}, '
                f'ca_file:{json.dumps(str(run / "tls/ca.pem"))}, verify:{"true" if label == "mtls" else "false"}}}\n')
            child, endpoint = peer.start(binary, run, label, extra=auth + tls)
            servers.append(child)
            peers[label] = {"endpoint": endpoint, "pid": child.pid}
        (run / "peers.json").write_text(json.dumps(peers, indent=2))
        if args.native:
            report["scope"] = "Official loopback fixture lifecycle only; native UI evidence is recorded separately"
            (run / "native-ready.json").write_text(json.dumps(peers, indent=2))
            print(run, flush=True)
            deadline = time.monotonic() + 2400
            while not (run / "stop-native").exists():
                if time.monotonic() > deadline or any(child.poll() is not None for child in servers):
                    raise RuntimeError("Native fixture deadline or early peer exit")
                time.sleep(.25)
        else:
            run_logged([str(probe), str(run)], run / "probe.log", timeout=100)
            report["wire"] = json.loads((run / "wire.json").read_text())
        for child in servers:
            sockets = subprocess.run(["lsof", "-nP", "-a", "-p", str(child.pid), "-iTCP", "-sTCP:ESTABLISHED"], capture_output=True, text=True)
            if sockets.returncode != 1 or sockets.stdout:
                raise RuntimeError("Probe left a client socket behind")
        report.update(status="passed", established_clients_after_probe=0)
    except BaseException as error:
        report.update(status="interrupted" if isinstance(error, KeyboardInterrupt) else "failed", error=str(error))
        raise
    finally:
        for child in servers:
            stop(child)
        report["owned_children_stopped"] = all(child.poll() is not None for child in servers)
        try:
            for info in peers.values():
                verify_released(urlparse(info["endpoint"]).port)
            report["listener_rebind"] = "passed"
        except OSError as error:
            report.update(status="cleanup-failed", listener_rebind=str(error))
        report["peers"] = peers
        (run / "result.json").write_text(json.dumps(report, indent=2) + "\n")
        print(run)
    if report["status"] != "passed":
        raise RuntimeError("Qualification did not pass cleanup")


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, interrupted)
    main()
