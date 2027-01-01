#!/usr/bin/env bash
# Exercise one hidden GPUI window in four fresh processes. No external input events.
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/rustman/paths.sh
[[ "$(uname -s)" == Darwin ]] || { echo "macOS only" >&2; exit 2; }
mkdir -p "$RUSTMAN_ACCEPTANCE_ROOT"
RUSTMAN_ACCEPTANCE_ROOT="$(mktemp -d "$RUSTMAN_ACCEPTANCE_ROOT/background.XXXXXXXX")"
export RUSTMAN_ACCEPTANCE_ROOT
unset RUSTMAN_ACCEPTANCE_WORKSPACE RUSTMAN_BACKGROUND_CYCLE
export RUSTMAN_DEV_BACKGROUND=1 RUSTMAN_WINDOW_DIAGNOSTICS=1 RUSTMAN_DEV_WINDOW_SIZE=1120x720
cargo build --locked --example background_peer
bash scripts/rustman/prepare-dev-native.sh
native="$RUSTMAN_ACCEPTANCE_ROOT/dev-native"
printf '%s' 'Rustman disposable background exercise' > "$native/workspace/.background-exercise"
if [[ "${RUSTMAN_BACKGROUND_REDIS:-}" == 1 ]]; then
    printf '%s' 'Redis dialog only' > "$native/workspace/.background-redis"
fi
for cycle in 1 2 3 4; do
    python3 - "$native" "$cycle" "$CARGO_TARGET_DIR/debug/rustman" <<'PY'
import atexit
import json
import os
from pathlib import Path
import subprocess
import sys
import time

root, cycle, binary = Path(sys.argv[1]), int(sys.argv[2]), sys.argv[3]

peer = None
env = dict(os.environ, RUSTMAN_BACKGROUND_CYCLE=str(cycle))
if cycle < 4:
    peer = subprocess.Popen([Path(binary).parent / "examples/background_peer", str(cycle)],
                            stdout=subprocess.PIPE, text=True)
    @atexit.register
    def cleanup():
        if peer.poll() is None:
            peer.terminate()
            peer.wait(timeout=3)
    tcp, ws = peer.stdout.readline().split()
    env.update(RUSTMAN_BACKGROUND_PORT=tcp, RUSTMAN_BACKGROUND_WS_PORT=ws)
subprocess.run(["bash", "scripts/rustman/reopen-dev-native.sh"], check=True, env=env)
checkpoint = root / f"cycle-{cycle}.log"
log = root / "logs/rustman-gui.log"
deadline = time.monotonic() + 45
while time.monotonic() < deadline:
    time.sleep(0.2)
    if not checkpoint.exists():
        continue
    rows = [line.split() for line in checkpoint.read_text().splitlines()]
    if not rows or any(len(row) != 7 for row in rows):
        continue
    if any(row[3] != "ok" for row in rows):
        raise SystemExit(f"Failed exercise in cycle {cycle}: {rows[-1]}")
    steps = 22 if peer else (8 if os.environ.get("RUSTMAN_BACKGROUND_REDIS") == "1" else 4)
    if len(rows) < steps:
        continue
    pid, handle = rows[0][:2]
    if [r[:4] for r in rows] != [[pid, handle, str(i), "ok"] for i in range(steps)]:
        raise SystemExit("Unexpected window or operation order")
    try:
        os.kill(int(pid), 0)
    except ProcessLookupError:
        break
else:
    raise SystemExit("The isolated exercise did not exit in time")
if peer:
    if peer.wait(timeout=3):
        raise SystemExit("Loopback peer failed")
    edits = rows[9:19]
    latency = sorted(int(row[4]) / 1000 for row in edits)
    received = [int(row[5]) for row in edits]
    frames = [int(row[6]) for row in edits]
    if not 0 < frames[0] < frames[-1] < 600 or int(rows[-1][6]) != 600:
        raise SystemExit("Draft edits did not overlap complete WebSocket reception")
    if not 0 < received[0] < received[-1] < 4800 or int(rows[-1][5]) != 4800:
        raise SystemExit("Draft edits did not overlap complete TCP reception")
    print(f"Edit + layout median {latency[5]:.1f} ms, max {latency[-1]:.1f} ms, "
          f"concurrent TCP {received[0]}..{received[-1]} bytes, 4800 bytes total, "
          f"WebSocket {frames[0]}..{frames[-1]}, 600 frames total")
subprocess.run(["python3", "scripts/rustman/check-dev-native-stopped.py", root.parent, binary],
               check=True)
content = log.read_text()
observations = [json.loads(line.split(" ", 1)[1]) for line in content.splitlines()
                if line.startswith("RUSTMAN_WINDOW ")]
if (sum(item["event"] == "installed" for item in observations) != cycle
        or any(item["active"] or item["visible"] for item in observations)
        or "GUI: panic" in content
        or content.count("GUI: window init complete") != cycle):
    raise SystemExit("Unexpected window activity, startup failure or incomplete diagnostics")
print(f"Cycle {cycle} passed, process {pid}, GPUI window {handle}, no activation observed")
if steps == 8:
    print("Redis TLS and masked ACL controls passed. Dialog dismissed without credentials or a connection.")
PY
done
printf 'Three edit/restart cycles and final readback passed in %s\n' "$native"
