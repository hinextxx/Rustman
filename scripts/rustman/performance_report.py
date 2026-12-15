#!/usr/bin/env python3
"""Summarize opt-in fixed workloads; never infer native timings from control RPCs."""
import argparse
import datetime
import hashlib
import json
import math
import platform
import re
from pathlib import Path
import subprocess


def percentile(samples, percent):
    if not samples or any(type(value) is not int or value < 0 for value in samples):
        raise ValueError("Expected nonempty nonnegative integer samples")
    return sorted(samples)[max(0, math.ceil(len(samples) * percent / 100) - 1)]


def summarize(lines):
    workloads, process = {}, []
    for line in lines:
        if not line.startswith("RUSTMAN_PERF "):
            continue
        record = json.loads(line.removeprefix("RUSTMAN_PERF "))
        if "workload" not in record:
            process.append(record)
            continue
        name, samples = record["workload"], record["samples"]
        if name in workloads or record["unit"] != "us":
            raise ValueError("Duplicate workload or unsupported unit")
        p95 = percentile(samples, 95)
        workloads[name] = {
            "unit": "us", "count": len(samples), "samples": samples,
            "p50": percentile(samples, 50), "p95": p95,
            "min": min(samples), "max": max(samples),
            "regression_p95_limit": max(p95 * 2, p95 + 1000) if len(samples) >= 30 else None,
        }
        for key in ("viewport", "first_frame_us"):
            if key in record:
                workloads[name][key] = record[key]
    if not workloads:
        raise ValueError("No performance samples found")
    return workloads, process


def command(*args):
    result = subprocess.run(args, capture_output=True, text=True, check=False)
    return result.stdout.strip() if result.returncode == 0 else None


def check_baseline(report, baseline):
    if report["hardware"] != baseline["hardware"] or report["compiler"] != baseline["compiler"] or report.get("profile") != baseline.get("profile"):
        raise ValueError("Timing baseline requires matching hardware, compiler and profile")
    failures = []
    for name, reference in baseline["workloads"].items():
        limit = reference.get("regression_p95_limit")
        if limit is not None:
            actual = report["workloads"].get(name)
            if actual is not None and actual.get("viewport") != reference.get("viewport"):
                raise ValueError("Native timing baseline requires matching viewport: " + name)
            if actual is None or actual["count"] < 30 or actual["p95"] > limit:
                failures.append(name)
    return failures


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--build-identity", type=Path)
    parser.add_argument("--profile", choices=("dev", "release"), default="dev")
    parser.add_argument("--executable", type=Path, action="append", default=[])
    parser.add_argument("logs", nargs="+", type=Path)
    args = parser.parse_args()
    workloads, process = summarize(line for path in args.logs for line in path.read_text().splitlines())
    report = {
        "version": 1, "recorded_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "source_commit": command("git", "rev-parse", "HEAD"),
        "compiler": command("rustc", "--version"), "profile": args.profile,
        "tracked_diff_sha256": hashlib.sha256(subprocess.check_output(["git", "diff", "HEAD", "--binary"])).hexdigest(),
        "test_executables": {binary: hashlib.sha256(Path(binary).read_bytes()).hexdigest()
                             for path in args.logs for binary in re.findall(r"Running .*?\((/[^\n]+)\)", path.read_text()) if Path(binary).is_file()},
        "executables": {str(path): hashlib.sha256(path.read_bytes()).hexdigest() for path in args.executable},
        "hardware": {"platform": platform.platform(), "machine": platform.machine(),
                     "model": command("sysctl", "-n", "hw.model") if platform.system() == "Darwin" else platform.processor(),
                     "cpu": command("sysctl", "-n", "machdep.cpu.brand_string") if platform.system() == "Darwin" else platform.processor(),
                     "memory_bytes": command("sysctl", "-n", "hw.memsize") if platform.system() == "Darwin" else None},
        "logs": {str(path): hashlib.sha256(path.read_bytes()).hexdigest() for path in args.logs},
        "workloads": workloads, "process_samples": process,
        "limitations": ["First launch is not OS-cache-flushed cold startup", "RSS is sampled, not a whole-process memory ceiling", "Model/control RPC duration is not measured", "Limits require comparable idle-machine runs with the same build profile"],
    }
    if args.build_identity:
        identity = json.loads(args.build_identity.read_text())
        base = args.build_identity.parent.resolve()
        for name, expected in identity["files"].items():
            path = (base / name).resolve()
            if base not in path.parents or hashlib.sha256(path.read_bytes()).hexdigest() != expected:
                raise ValueError("Native build identity mismatch: " + name)
        report["source_commit"] = identity["source_commit"]
        report["tracked_diff_sha256"] = identity["tracked_diff_sha256"]
        report["compiler"] = identity["compiler"]
        report["native_build_identity"] = {"path": str(args.build_identity),
                                           "sha256": hashlib.sha256(args.build_identity.read_bytes()).hexdigest(),
                                           "files": identity["files"]}
    failures = check_baseline(report, json.loads(args.baseline.read_text())) if args.baseline else []
    report["regressions"] = failures
    with args.output.open("x") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
    for name, entry in workloads.items():
        print(f"{name}: p50={entry['p50']} us p95={entry['p95']} us n={entry['count']}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
