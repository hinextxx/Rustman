#!/usr/bin/env python3
"""Reproduce unchanged registry candidate graphs without editing product graphs.

Source paths.sh first. This source/feature gate does not qualify wire behavior.
Candidate manifests and logs are evidence, never an alternate build target.
"""
import argparse
import datetime
import json
import os
import re
from pathlib import Path
import subprocess
from upstream_graph import inspect_active_graph, verify_registry_sources

CANDIDATES = {
    "mqtt": 'rumqttc = { version = "=0.25.1", default-features = false, features = ["use-rustls-no-provider", "url", "websocket"] }',
    "socketio": 'sioc = "=0.5.0"',
    "storage": 'turso = { version = "=0.7.2", default-features = false, features = ["pure-rust-crypto"] }',
    "s7": 'snap7-server = "=0.1.7"',
    "ethernet-ip": 'rust-ethernet-ip = { version = "=1.2.1", default-features = false }',
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", choices=CANDIDATES)
    parser.add_argument("--online", action="store_true", help="Allow registry metadata and source downloads")
    parser.add_argument("--version", help="Inspect an explicit published version without changing product dependencies")
    args = parser.parse_args()
    dependency = CANDIDATES[args.candidate]
    if args.version:
        if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?", args.version):
            parser.error("Use an explicit Cargo release version")
        dependency = re.sub(r'"=[^"]+"', f'"={args.version}"', dependency, count=1)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    expected = (Path(os.environ["RUSTMAN_WORK_DIR"]) / "target").resolve()
    if target != expected:
        raise SystemExit("Use the shared default-dev Cargo target")
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    if Path(os.environ["RUSTMAN_WORK_DIR"]).resolve() not in root.parents:
        raise SystemExit("Acceptance evidence must stay under RUSTMAN_WORK_DIR")
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%S%f")
    output = root / "upstream-qualification" / (args.candidate + "-" + stamp)
    (output / "src").mkdir(parents=True)
    (output / "src/main.rs").write_text("fn main() {}\n")
    (output / "Cargo.toml").write_text(
        '[package]\nname = "rustman-upstream-qualification"\nversion = "0.0.0"\n'
        'edition = "2021"\npublish = false\n[workspace]\n[dependencies]\n'
        + dependency + "\n")
    host = next(line.split(": ", 1)[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host: "))
    report = {"candidate": args.candidate, "dependency": dependency, "host": host,
              "evidence": str(output),
              "scope": "Active host normal/build graph and registry integrity only; no runtime qualification"}
    try:
        result = subprocess.run(["cargo", "metadata", *([] if args.online else ["--offline"]), "--format-version", "1",
            "--filter-platform", host, "--manifest-path", str(output / "Cargo.toml")],
            capture_output=True, text=True, timeout=240)
        (output / "metadata.stderr").write_text(result.stderr)
        if result.returncode:
            report["status"] = "resolution-failed" if args.online else "unresolved-cache-or-requirement"
        else:
            graph = json.loads(result.stdout)
            (output / "metadata.json").write_text(result.stdout)
            report.update(inspect_active_graph(graph, output / "Cargo.toml", host, output))
            report["verified_registry_sources"] = verify_registry_sources(report["resolved_normal_build"])
    except (subprocess.SubprocessError, OSError, ValueError) as error:
        report.update(status="qualification-incomplete", error=str(error))
    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))
    if report["status"] in ("qualification-incomplete", "resolution-failed", "unresolved-cache-or-requirement"):
        raise SystemExit(2)


if __name__ == "__main__":
    main()
