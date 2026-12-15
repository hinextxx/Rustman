#!/usr/bin/env python3
"""Inspect exact, unchanged upstream candidates without changing product graphs.

Source paths.sh first. Registry resolution is not wire or pure-Rust qualification:
the report also inventories build scripts and native links for source inspection.
Only owned probe manifests are generated; upstream manifests are never edited.
"""
import argparse
import datetime
import json
import os
from pathlib import Path
import subprocess
from upstream_graph import inspect_active_graph, verify_registry_sources
from peer_tools import desktop_runtime_pins


CANDIDATES = {
    "snmp": 'async-snmp = { version = "=0.18.1", default-features = false, features = ["agent", "crypto-rustcrypto"] }',
    "nats": 'async-nats = { version = "=0.50.0", default-features = false, features = ["jetstream", "nkeys"] }',
    "amqp": 'amqprs = { version = "=2.1.5", default-features = false }',
    "amqp-tls": 'amqprs = { version = "=2.1.5", default-features = false, features = ["tls"] }',
    "lapin-tls": 'lapin = { version = "=4.12.2", default-features = false, features = ["tokio", "rustls", "rustls-webpki-roots-certs"] }',
    "redis": 'redis = { version = "=1.7.1", default-features = false, features = ["tokio-comp"] }',
    "redis-tls": 'redis = { version = "=1.7.1", default-features = false, features = ["tokio-rustls-comp", "tls-rustls-webpki-roots"] }',
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", choices=CANDIDATES)
    parser.add_argument("--online", action="store_true")
    parser.add_argument("--check", action="store_true", help="Compile the admitted graph using the shared dev target")
    parser.add_argument("--desktop-tokio", action="store_true",
                        help="Reproduce the current desktop exact Tokio pin")
    parser.add_argument("--desktop-tls", action="store_true",
                        help="Qualify with the existing explicit Rust TLS provider and compatible pins")
    args = parser.parse_args()
    volume = Path(os.environ["RUSTMAN_WORK_DIR"]).resolve()
    if Path(os.environ["CARGO_TARGET_DIR"]).resolve() != volume / "target":
        raise SystemExit("Use the single shared default-dev target")
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    if volume not in root.parents or volume / "target" in root.parents:
        raise SystemExit("Use a volume-scoped acceptance directory outside target")
    dependency = CANDIDATES[args.candidate]
    if args.desktop_tokio:
        pins = desktop_runtime_pins()
        dependency += f'\ntokio = {{ version = "{pins["tokio"]}", default-features = false }}'
        dependency += f'\ntokio-util = {{ version = "{pins["tokio-util"]}", default-features = false }}'
    if args.desktop_tls:
        dependency += '\nrustls = { version = "=0.23.36", default-features = false, features = ["std", "tls12"] }'
        dependency += '\ntokio-rustls = { version = "=0.26.4", default-features = false, features = ["tls12"] }'
        dependency += '\nrustls-graviola = "=0.4.0"'
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%S%f")
    output = root / "protocol-qualification" / (args.candidate + "-" + stamp)
    (output / "src").mkdir(parents=True)
    (output / "src/main.rs").write_text("fn main() {}\n")
    (output / "Cargo.toml").write_text(
        '[package]\nname = "rustman-protocol-qualification"\nversion = "0.0.0"\n'
        'edition = "2021"\npublish = false\n[workspace]\n[dependencies]\n'
        + dependency + "\n")
    rustc = subprocess.check_output(["rustc", "-vV"], text=True)
    host = next(line.split(": ", 1)[1] for line in rustc.splitlines() if line.startswith("host: "))
    command = ["cargo", "metadata", *([] if args.online else ["--offline"]),
               "--format-version", "1", "--filter-platform", host,
               "--manifest-path", str(output / "Cargo.toml")]
    report = {"candidate": args.candidate, "dependency": dependency, "host": host,
              "evidence": str(output), "rustc": rustc,
              "scope": "Registry graph only; source, lifecycle and real-peer gates remain required"}
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=240)
        (output / "metadata.stderr").write_text(result.stderr)
        if result.returncode:
            report["status"] = "resolution-failed" if args.online else "unresolved-cache-or-requirement"
        else:
            graph = json.loads(result.stdout)
            (output / "metadata.json").write_text(result.stdout)
            report.update(inspect_active_graph(graph, output / "Cargo.toml", host, output))
            report["verified_registry_sources"] = verify_registry_sources(report["resolved_normal_build"])
            if args.check and not report["native_paths"]:
                with (output / "check.log").open("w") as log:
                    checked = subprocess.run(["cargo", "check", "--offline", "--locked",
                        "--manifest-path", str(output / "Cargo.toml")], stdout=log,
                        stderr=subprocess.STDOUT, timeout=240)
                report["compile_status"] = "passed" if checked.returncode == 0 else "failed"
    except subprocess.TimeoutExpired:
        report["status"] = "qualification-deadline"
    except (subprocess.SubprocessError, OSError, ValueError) as error:
        report.update(status="qualification-incomplete", error=str(error))
    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({key: report[key] for key in ("candidate", "status", "evidence", "scope")}, indent=2))
    if report["status"] in ("resolution-failed", "unresolved-cache-or-requirement", "qualification-deadline", "qualification-incomplete") or report.get("compile_status") == "failed":
        raise SystemExit(2)


if __name__ == "__main__":
    main()
