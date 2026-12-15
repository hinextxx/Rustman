#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$root/scripts/rustman/paths.sh"
app="${1:-$RUSTMAN_PACKAGE_DIR/Rustman.app}"
python3 "$root/scripts/rustman/package_evidence.py" verify "$app" \
    --manifest "$(dirname "$app")/package-provenance.json"
mkdir -p "$rustman_acceptance_root"
evidence="$(mktemp -d "$rustman_acceptance_root/packaged-workflow-XXXXXX")"
# Run outside the source and bundle, using trusted explicit helper paths.
cd "$evidence"
"$app/Contents/Resources/rustman-runner" \
    --storage-worker "$app/Contents/Resources/rustman-storaged" \
    run-bundle --input "$root/docs/examples/ci-workflow.json" --profile 1 \
    --report "$evidence/report.json" --junit "$evidence/report.xml" \
    > "$evidence/stdout.json" 2> "$evidence/stderr.log"
python3 - "$evidence" <<'PY'
import json
from pathlib import Path
import sys
import xml.etree.ElementTree as ET

path = Path(sys.argv[1])
data = json.loads((path / "report.json").read_text())
assert data == json.loads((path / "stdout.json").read_text())
report = data["report"]
assert report["status"] == "Completed" and len(report["results"]) == 1
result = report["results"][0]
assert result["status"] == "Passed" and result["http_status"] == 201
assert len(result["rules"]) == 2
xml = ET.parse(path / "report.xml")
assert len(xml.findall(".//testcase")) == 1
assert xml.getroot().get("failures") == "0" and xml.getroot().get("errors") == "0"
print("Packaged HTTP workflow, JSON/stdout equality and independent JUnit parsing passed:", path)
PY
