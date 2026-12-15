#!/usr/bin/env python3
"""Test-only external HTTP peer and client definition files; no product dependency."""
import argparse
import csv
import json
import os
import select
import subprocess
from pathlib import Path
from http.server import BaseHTTPRequestHandler, HTTPServer
import time


def write_fixtures(directory):
    point = dict(name="Imported temperature", enabled=True, target="holding:100",
                 count=1, data_type="uint16", unit=1, address_base=0,
                 byte_swap=False, word_order="big", scale="1", offset="0")
    document = dict(kind="rustman.client-point-list", version=1,
                    protocol="modbus-tcp", name="External pump", interval_ms=1000,
                    points=[point])
    (directory / "client-points.json").write_text(json.dumps(document, indent=2))
    row = {key: value for key, value in document.items() if key != "points"}
    row["list_name"] = row.pop("name")
    row.update(point)
    row["enabled"], row["byte_swap"] = "true", "false"
    with (directory / "client-points.csv").open("w", newline="") as output:
        writer = csv.DictWriter(output, fieldnames=list(row))
        writer.writeheader()
        writer.writerow(row)
    invalid = json.loads(json.dumps(document))
    invalid["points"][0]["count"] = 0
    (directory / "invalid-client-points.json").write_text(json.dumps(invalid))
    (directory / "service-points.json").write_text(json.dumps(
        dict(version=1, protocol="modbus", points=[])))
    management = json.loads(json.dumps(document))
    management["points"].append(dict(point, name="Imported pressure", target="holding:101"))
    (directory / "management-points.json").write_text(json.dumps(management, indent=2))
    monitor = dict(kind="rustman.opcua-monitor-group", version=1, name="External monitoring",
                   publishing_ms=500, sampling_ms=250, queue_size=3, discard_oldest=False,
                   absolute_deadband="0.5", nodes=[dict(node_id="i=2258", enabled=True),
                                                dict(node_id="i=2259", enabled=False)])
    (directory / "monitor-group.json").write_text(json.dumps(monitor, indent=2))
    metadata = {key: value for key, value in monitor.items() if key != "nodes"}
    metadata["discard_oldest"] = "false"
    with (directory / "monitor-group.csv").open("w", newline="") as output:
        writer = csv.DictWriter(output, fieldnames=[*metadata, "node_id", "enabled"])
        writer.writeheader()
        for node in monitor["nodes"]:
            writer.writerow(dict(metadata, node_id=node["node_id"], enabled=str(node["enabled"]).lower()))
    monitor["queue_size"] = 0
    (directory / "invalid-monitor-group.json").write_text(json.dumps(monitor))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--artifact-dir", type=Path, required=True)
    parser.add_argument("--serve", action="store_true")
    parser.add_argument("--iotd", type=Path, help="Optional same-adapter Modbus peer in an independent process")
    parser.add_argument("--duration", type=int, default=600)
    args = parser.parse_args()
    root = Path(os.environ["RUSTMAN_ACCEPTANCE_ROOT"]).resolve()
    directory = args.artifact_dir.resolve()
    if root not in directory.parents or not 1 <= args.duration <= 1800:
        parser.error("Use a directory below RUSTMAN_ACCEPTANCE_ROOT and duration 1..1800")
    directory.mkdir(parents=True, exist_ok=True)
    write_fixtures(directory)
    if not args.serve:
        print(directory, flush=True)
        return

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            body = b'{"peer":"python-stdlib","independent":true}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def setup(self):
            super().setup()
            self.connection.settimeout(2)

        def log_message(self, fmt, *values):
            message = fmt % values
            with (directory / "http.log").open("a") as output:
                output.write(message + "\n")
            print(message, flush=True)

    worker = None
    worker_log = None
    try:
        if args.iotd:
            worker_log = (directory / "iotd.log").open("w")
            worker = subprocess.Popen([str(args.iotd.resolve())], stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, stderr=worker_log, cwd=directory,
                                      text=True, start_new_session=True)
            point = dict(id="peer-point", device_id="", name="Peer value", target="holding:100",
                         data_type="uint16", value=dict(type="unsigned", value=2468), access="read_write")
            request = dict(id=1, command=dict(command="start_configured_simulator",
                profile=dict(protocol="modbus-tcp", bind="127.0.0.1:0", points=[point])))
            worker.stdin.write(json.dumps(request) + "\n")
            worker.stdin.flush()
            if not select.select([worker.stdout], [], [], 10)[0]:
                raise RuntimeError("Modbus peer startup timed out")
            reply = json.loads(worker.stdout.readline())
            (directory / "modbus-peer.json").write_text(json.dumps(reply, indent=2))
            if reply["outcome"]["status"] != "ok":
                raise RuntimeError(reply)
            print("Same-adapter Modbus peer: " + json.dumps(reply["outcome"]["data"]["data"]["endpoint"]), flush=True)
        serve_http(directory, args.duration, Handler)
    finally:
        if worker:
            worker.stdin.close()
            try:
                worker.wait(timeout=5)
            except subprocess.TimeoutExpired:
                worker.terminate()
                try:
                    worker.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    worker.kill()
                    worker.wait()
        if worker_log:
            worker_log.close()


def serve_http(directory, duration, handler):
    with HTTPServer(("127.0.0.1", 0), handler) as server:
        server.timeout = 0.25
        endpoint = f"http://127.0.0.1:{server.server_port}/independent"
        (directory / "peer.json").write_text(json.dumps(dict(endpoint=endpoint, pid=os.getpid())))
        print(endpoint, flush=True)
        deadline = time.monotonic() + duration
        try:
            while time.monotonic() < deadline:
                server.handle_request()
        except KeyboardInterrupt:
            pass
    print("External HTTP peer closed", flush=True)


if __name__ == "__main__":
    main()
