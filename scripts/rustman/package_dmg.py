"""Build a drag-to-Applications image and inspect its mounted contents."""
import argparse
import os
import plistlib
import subprocess
from pathlib import Path

import dmgbuild
from ds_store import DSStore

from package_evidence import sha256, verify
from update_packages import make_full


POSITIONS = {"Rustman.app": (157, 209), "Applications": (483, 209)}
HELPERS = ("storaged", "iotd", "sim", "runner", "script-worker")


def validate_volume(volume, manifest, arch):
    app = volume / "Rustman.app"
    if app.is_symlink() or os.readlink(volume / "Applications") != "/Applications":
        raise ValueError("Unexpected installer contents")
    with DSStore.open(str(volume / ".DS_Store"), "r") as store:
        for name, location in POSITIONS.items():
            if store[name]["Iloc"] != location:
                raise ValueError(f"Incorrect Finder position for {name}")
        if store["."]["icvp"]["backgroundType"] != 2:
            raise ValueError("Missing Finder background")
    verify(app, manifest)
    contents = app / "Contents"
    metadata = plistlib.loads((contents / "Info.plist").read_bytes())
    if metadata["CFBundleIdentifier"] != "io.rustman.desktop":
        raise ValueError("Expected the desktop distribution bundle")
    if not (contents / "Resources" / metadata["CFBundleIconFile"]).is_file():
        raise ValueError("Missing app icon")
    executables = [contents / "MacOS" / "Rustman"]
    executables.extend(contents / "Resources" / f"rustman-{name}" for name in HELPERS)
    for binary in executables:
        actual = subprocess.check_output(["lipo", "-archs", binary], text=True).strip()
        if actual != arch or not os.access(binary, os.X_OK):
            raise ValueError(f"Expected an executable for {arch} at {binary}, found {actual}")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
    print(f"Verified the Finder layout, Applications link, manifest and six {arch} binaries")


def verify_image(image, manifest, arch):
    subprocess.run(["hdiutil", "verify", image], check=True)
    mounted = plistlib.loads(subprocess.check_output(
        ["hdiutil", "attach", "-readonly", "-nobrowse", "-noautoopen", "-plist", image]))
    entities = mounted["system-entities"]
    try:
        volume, = [Path(entry["mount-point"]) for entry in entities if "mount-point" in entry]
        validate_volume(volume, manifest, arch)
    finally:
        subprocess.run(["hdiutil", "detach", entities[0]["dev-entry"]], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("architecture", choices=["arm64", "x86_64"])
    args = parser.parse_args()
    app = args.package / "Rustman.app"
    manifest = args.package / "package-provenance.json"
    verify(app, manifest)
    version = plistlib.loads((app / "Contents/Info.plist").read_bytes())["CFBundleShortVersionString"]
    args.output.mkdir(parents=True, exist_ok=True)
    image = args.output / f"Rustman-{version}-macos-{args.architecture}.dmg"
    dmgbuild.build_dmg(str(image), "Rustman", settings={
        "format": "UDZO",
        "files": [str(app)],
        "symlinks": {"Applications": "/Applications"},
        "background": str(args.package / "artwork" / "Install.png"),
        "window_rect": ((180, 165), (640, 360)),
        "icon_size": 112,
        "text_size": 14,
        "icon_locations": POSITIONS,
        # Hiding the extension would add FinderInfo to the signed app.
    })
    verify_image(image, manifest, args.architecture)
    make_full(app, args.output, f"macos-{args.architecture}", version)
    image.with_suffix(".dmg.sha256").write_text(f"{sha256(image)}  {image.name}\n")


if __name__ == "__main__":
    main()
