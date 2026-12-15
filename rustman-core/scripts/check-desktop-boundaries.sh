#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 - "$root" <<'PY'
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
violations = []
delivery_owners = ["src/gui/run.rs", "src/gui/native_controller.rs", "src/gui/update.rs", "src/gui/intent/admission.rs", "src/gui/views/app_view/mod.rs"]
delivery_owners.extend(
    str(path.relative_to(root))
    for path in sorted((root / "src/gui/native_controller").rglob("*.rs"))
    if "tests" not in path.parts and path.name != "tests.rs"
)
for owner in delivery_owners:
    source = (root / owner).read_text()
    if re.search(r"Unbounded(?:Sender|Receiver)<(?:GuiIntent|GuiUpdate|NativeControllerEvent|WebSocketEvent)>", source):
        violations.append(f"Desktop delivery must use bounded channels: {owner}")
    if re.search(r"let \((?:tx_intent|tx_update|internal_tx|event_tx),[^;]+unbounded_channel", source):
        violations.append(f"Desktop delivery constructs an unbounded channel: {owner}")
for path in (root / "rustman-core/crates").rglob("*.rs"):
    if re.search(r"crate::(?:gui|app|models|cli|tui)::", path.read_text()):
        violations.append(f"Core imports legacy host code: {path.relative_to(root)}")
for path in (root / "src/gui/views").rglob("*.rs"):
    if re.search(r"cx\.update_window[^\n]*\n\s*window\.open_dialog", path.read_text()):
        violations.append(f"Dialog reacquires an already borrowed window; use open_deferred_dialog: {path.relative_to(root)}")
    if re.search(r"rustman_(?:network|protocol_runtime)::|spawn_protocol_runtime|(?:Graphql|Sse|SocketIo|Mqtt)Adapter", path.read_text()):
        violations.append(f"View constructs or imports concrete network services: {path.relative_to(root)}")
    if re.search(r"rustman_infrastructure::|GuiSessionRepository|JsonDocumentRepository", path.read_text()):
        violations.append(f"View owns a storage repository or transport: {path.relative_to(root)}")
storage_host = (root / "src/gui/storage.rs").read_text()
http_host = (root / "src/gui/native_controller/execution.rs").read_text()
if re.search(r"\b(?:run_pre_request_script|run_post_request_script|prepare_request_with_options)\s*\(", http_host):
    violations.append("Desktop HTTP host owns application workflow instead of invoking the use case")
if re.search(r"RUNTIME_STORE|OnceLock|ChildTursoStore|StorageRequest|StorageResponse|read_line|std::process::", storage_host):
    violations.append("Desktop storage composition contains a singleton or duplicated wire implementation")
remaining = sorted(path.name for path in (root / "src/gui/protocol").rglob("*.rs"))
if remaining != ["mod.rs"]:
    violations.append(f"GUI still owns protocol implementations: {remaining}")
if violations:
    raise SystemExit("\n".join(violations))
print("Desktop network and storage boundaries passed.")
PY
