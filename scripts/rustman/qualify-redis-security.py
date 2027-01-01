#!/usr/bin/env python3
"""Run the Redis security exercise against isolated, TLS-only official Redis peers."""
import argparse
from contextlib import contextmanager, ExitStack
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import tempfile
import time

from peer_tools import interrupted, run_logged, stop, verify_released


def certificates(directory):
    def openssl(*args):
        subprocess.run([os.environ.get("OPENSSL", "openssl"), *args], cwd=directory,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)

    common = ["-newkey", "rsa:2048", "-noenc", "-sha256"]
    for ca in ["ca", "other-ca"]:
        openssl("req", "-x509", *common, "-days", "2", "-subj", "/CN=" + ca,
                "-addext", "basicConstraints=critical,CA:TRUE,pathlen:0",
                "-addext", "keyUsage=critical,keyCertSign,cRLSign",
                "-keyout", ca + ".key", "-out", ca + ".pem")
    for name, san in [("server", "IP:127.0.0.1,DNS:localhost"),
                      ("wrong", "DNS:unrelated.invalid"), ("client", "DNS:client.invalid")]:
        usage = "clientAuth" if name == "client" else "serverAuth"
        openssl("req", "-new", *common, "-subj", "/CN=" + name,
                "-keyout", name + ".key", "-out", name + ".csr")
        (directory / "extensions").write_text(
            "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\n"
            f"extendedKeyUsage={usage}\nsubjectAltName={san}\n")
        openssl("x509", "-req", "-sha256", "-days", "1", "-in", name + ".csr",
                "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial",
                "-extfile", "extensions", "-out", name + ".pem")


@contextmanager
def peer(binary, root, label, tls, password):
    work = root / label
    work.mkdir()
    cert = "wrong" if label == "wrong" else "server"
    digest = hashlib.sha256(password).hexdigest()
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    configuration = work / "peer.conf"
    configuration.write_text(f"""bind 127.0.0.1
protected-mode yes
port 0
tls-port {port}
tls-cert-file {tls}/{cert}.pem
tls-key-file {tls}/{cert}.key
tls-ca-cert-file {tls}/ca.pem
tls-auth-clients {"yes" if label == "mtls" else "no"}
save ""
appendonly no
maxmemory 32mb
maxclients 32
user default {"on nopass +ping +hello +select" if label == "anonymous" else "off"}
user probe-acl-redis on #{digest} ~* &* -@all +ping +hello +select +type +get +strlen +ttl +scan +set +subscribe +psubscribe +unsubscribe +punsubscribe +publish
user probe-acl-limited on #{digest} ~public:* &public:* -@all +ping +hello +select +get +subscribe +unsubscribe
""")
    log = work / "server.log"
    with log.open("wb") as output:
        proc = subprocess.Popen([binary, configuration], cwd=work, stdin=subprocess.DEVNULL,
                                stdout=output, stderr=subprocess.STDOUT)
        try:
            start = time.monotonic()
            while "Ready to accept connections" not in log.read_text():
                if proc.poll() is not None or time.monotonic() - start > 8:
                    raise RuntimeError("Redis TLS peer failed to start")
                time.sleep(0.05)
            yield port
        finally:
            stop(proc)
            verify_released(port)
            configuration.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--download", action="store_true")
    args = parser.parse_args()
    os.umask(0o077)
    signal.signal(signal.SIGTERM, interrupted)
    volume = Path(os.environ["RUSTMAN_WORK_DIR"]).resolve()
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    if target != volume / "target" or volume not in root.parents or target in root.parents or root == target:
        raise RuntimeError("Source scripts/rustman/paths.sh and use a disposable acceptance directory")
    root.mkdir(parents=True, exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix="redis-secure-", dir=root))
    print(run, flush=True)
    spec = importlib.util.spec_from_file_location("fixture", Path(__file__).with_name("qualify-redis-peer.py"))
    fixture = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(fixture)
    binary = fixture.prepare(volume / "acceptance", args.download, tls=True)
    build = ["cargo", "build", "--locked", "--offline"]
    run_logged([*build, "--manifest-path", "rustman-storage/Cargo.toml", "--bin", "rustman-storaged"],
               run / "storage-build.log")
    run_logged([*build, "--example", "redis_security_acceptance"], run / "build.log")
    password = secrets.token_hex(24).encode("ascii")
    with tempfile.TemporaryDirectory(dir=run) as temp, ExitStack() as peers:
        tls = Path(temp)
        certificates(tls)
        ports = [peers.enter_context(peer(binary, run, name, tls, password))
                 for name in ("auth", "mtls", "wrong", "anonymous")]
        result = subprocess.run([target / "debug/examples/redis_security_acceptance", run, tls,
                                 *map(str, ports)], input=password, timeout=80, capture_output=True)
        # Never retain unexpected server diagnostics that contain either credential.
        markers = [password, b"probe-acl-redis", b"probe-acl-limited", b"BEGIN PRIVATE KEY"]
        for data in [result.stdout, result.stderr, *(p.read_bytes() for p in (run / "workspace").rglob("*") if p.is_file())]:
            if any(marker in data for marker in markers):
                raise RuntimeError("Redis credential appeared in application data or diagnostics")
        (run / "exercise.log").write_bytes(result.stdout + result.stderr)
        result.check_returncode()
    report = {"peer": "Redis " + fixture.VERSION, "scope": "official loopback TLS and ACL",
              "application": result.stdout.decode().splitlines(), "listeners_released": True}
    (run / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print("Passed", run / "result.json")


if __name__ == "__main__":
    main()
