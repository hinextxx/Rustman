"""Build and exercise a self-contained Windows or Linux desktop directory."""
import json
import os
import platform
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import xml.etree.ElementTree as ET

from package_evidence import MANIFESTS, ROOT, command, notices, provenance, sha256, verify
from update_packages import make_full, write_marker


BINARIES = {
    "Cargo.toml": ["rustman"],
    "rustman-storage/Cargo.toml": ["rustman-storaged"],
    "rustman-iot/Cargo.toml": ["rustman-iotd"],
    "rustman-core/Cargo.toml": ["rustman-sim", "rustman-script-worker", "rustman-runner"],
}
SUFFIX = ".exe" if os.name == "nt" else ""


def smoke(directory, scratch):
    desktop = directory / ("rustman" + SUFFIX)
    if os.name == "nt" and b"Microsoft.Windows.Common-Controls" not in desktop.read_bytes():
        raise ValueError("The packaged desktop is missing the Windows common controls manifest")
    identity = subprocess.check_output([desktop, "--build-identity"], cwd=scratch,
                                       text=True, timeout=45).strip()
    if identity != "desktop":
        raise ValueError("Expected the normal desktop executable")
    runner = directory / ("rustman-runner" + SUFFIX)
    storage = directory / ("rustman-storaged" + SUFFIX)
    report, junit = scratch / "report.json", scratch / "report.xml"
    result = subprocess.run([runner, "--storage-worker", storage, "run-bundle",
                             "--input", ROOT / "docs/examples/ci-workflow.json", "--profile", "1",
                             "--report", report, "--junit", junit], cwd=scratch,
                            stdout=subprocess.PIPE, check=True, timeout=120)
    data = json.loads(report.read_bytes())
    sample, = data["report"]["results"]
    xml = ET.parse(junit)
    if (data != json.loads(result.stdout) or data["report"]["status"] != "Completed"
            or sample["status"] != "Passed" or sample["http_status"] != 201
            or len(sample["rules"]) != 2 or len(xml.findall(".//testcase")) != 1
            or xml.getroot().get("failures") != "0" or xml.getroot().get("errors") != "0"):
        raise ValueError("Packaged workflow reports did not match")
    print("Desktop identity, packaged HTTP workflow, JSON and JUnit passed")


def main():
    system = platform.system().lower()
    triple = {"windows": "x86_64-pc-windows-msvc", "linux": "x86_64-unknown-linux-gnu"}[system]
    if f"host: {triple}" not in command("rustc", "-vV").splitlines():
        raise ValueError("Expected a native x86-64 toolchain")
    target = Path(json.loads(command("cargo", "metadata", "--locked", "--no-deps",
                                     "--format-version", "1"))["target_directory"])
    os.environ["CARGO_TARGET_DIR"] = str(target)
    for manifest in MANIFESTS:
        subprocess.run(["cargo", "fetch", "--locked", "--manifest-path", manifest], cwd=ROOT,
                       check=True)
    output = ROOT / "acceptance/download"
    output.mkdir(parents=True, exist_ok=True)
    evidence = ROOT / "acceptance/verification"
    evidence.mkdir(parents=True, exist_ok=True)
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    name = f"Rustman-{version}-{system}-x86_64"
    with tempfile.TemporaryDirectory(dir=output.parent) as scratch:
        stage = Path(scratch) / "Rustman"
        stage.mkdir()
        for manifest, binaries in BINARIES.items():
            selection = [arg for binary in binaries for arg in ("--bin", binary)]
            subprocess.run(["cargo", "build", "--locked", "--release", "--manifest-path", manifest,
                            *selection], check=True, cwd=ROOT)
            for binary in binaries:
                shutil.copy2(target / "release" / (binary + SUFFIX), stage)
        shutil.copy2(ROOT / "LICENSE", stage)
        notices(stage / "ThirdParty")
        platform_id = system + "-x86_64"
        write_marker(stage, platform_id, version)
        manifest = evidence / "package-provenance.json"
        provenance(stage, manifest)
        extension = "zip" if system == "windows" else "gztar"
        archive = Path(shutil.make_archive(str(output / name), extension, scratch, "Rustman"))
        extracted = Path(scratch) / "extracted"
        shutil.unpack_archive(archive, extracted)
        verify(extracted / "Rustman", manifest)
        smoke(extracted / "Rustman", extracted)
        make_full(extracted / "Rustman", output, platform_id, version)
        archive.with_name(archive.name + ".sha256").write_text(
            f"{sha256(archive)}  {archive.name}\n", encoding="ascii", newline="\n")


if __name__ == "__main__":
    main()
