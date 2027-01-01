"""Rebuild the previous signed stable package for native workspace readback in CI."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from update_packages import check_identity
from update_release import BASELINE, rebuild_baseline


REPOSITORY = "https://github.com/hinextxx/Rustman/releases/download"


def fetch(directory, name, limit):
    # Only fetch desktop release assets named by this checkout.
    # No tokens are required, including on redirects to GitHub's asset host.
    path = directory / name
    subprocess.run(["curl", "--disable", "--fail", "--silent", "--show-error", "--location",
                    "--proto", "=https", "--max-redirs", "5", "--retry", "3",
                    "--connect-timeout", "15", "--max-time", "240",
                    "--max-filesize", str(limit), "--output", str(path),
                    f"{REPOSITORY}/v{BASELINE}/{name}"], check=True)
    if not 0 < path.stat().st_size <= limit:
        raise ValueError("Unexpected release asset size")
    return path


def previous_installation(output, platform, version):
    check_identity(platform, version, BASELINE)
    if (os.environ.get("GITHUB_ACTIONS") != "true"
            or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"
            or os.environ.get("GITHUB_EVENT_NAME") != "push"
            or os.environ.get("GITHUB_REF") != "refs/heads/main"
            or output.name != "previous" or output.exists() or output.is_symlink()
            or not output.parent.name.startswith("installation-exercise-")
            or not output.parent.parent.samefile(Path(os.environ["GITHUB_WORKSPACE"]) / "acceptance")):
        raise ValueError("Expected a disposable hosted installation exercise on main")
    if sys.platform == "darwin":
        prefix = subprocess.check_output(["brew", "--prefix", "openssl@3"], text=True).strip()
        os.environ["OPENSSL"] = str(Path(prefix) / "bin/openssl")
    with tempfile.TemporaryDirectory(dir=output.parent) as scratch:
        directory = Path(scratch)
        rebuild_baseline(platform, BASELINE, output, lambda name, limit: fetch(directory, name, limit))
    print(f"Verified baseline {BASELINE} for {platform}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    parser.add_argument("platform")
    parser.add_argument("version")
    args = parser.parse_args()
    previous_installation(args.output, args.platform, args.version)
