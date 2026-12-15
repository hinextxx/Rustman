"""Small owned-process helpers for explicitly authorized loopback fixtures."""
import json
from pathlib import Path
import socket
import subprocess


def interrupted(_signal, _frame):
    raise KeyboardInterrupt()


def desktop_runtime_pins():
    root = Path(__file__).resolve().parents[2]
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--manifest-path", str(root / "Cargo.toml"),
        "--locked", "--offline", "--no-deps", "--format-version", "1"], text=True, cwd=root))
    desktop = next(package for package in metadata["packages"] if package["name"] == "rustman")
    pins = {dependency["name"]: dependency["req"] for dependency in desktop["dependencies"]
            if dependency["name"] in {"tokio", "tokio-util"} and dependency["kind"] is None}
    if len(pins) != 2 or any(not value.startswith("=") for value in pins.values()):
        raise RuntimeError("Qualification requires reviewed exact desktop runtime pins")
    return pins


def stop(process):
    if process and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def run_logged(command, log, timeout=240, cwd=None):
    with log.open("w") as output:
        result = subprocess.run(command, stdout=output, stderr=subprocess.STDOUT,
                                timeout=timeout, cwd=cwd)
    if result.returncode:
        raise RuntimeError(f"Command failed; see {log}")


def verify_released(port):
    # Allow ordinary closed-connection TIME_WAIT, never sharing a live listener.
    with socket.socket() as check:
        check.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        check.bind(("127.0.0.1", port))
        check.listen(1)
