#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
    printf 'The macOS application bundle can only be created on macOS.\n' >&2
    exit 1
fi

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$root/scripts/rustman/paths.sh"
output_root="$RUSTMAN_PACKAGE_DIR"
app="$output_root/Rustman.app"
contents="$app/Contents"
macos="$contents/MacOS"
resources="$contents/Resources"

if [[ "${RUSTMAN_SKIP_BUILD:-0}" != "1" || "${RUSTMAN_ACCEPTANCE:-0}" == "1" ]]; then
    "$root/scripts/rustman/build-release.sh"
fi

desktop="$rustman_desktop_target/release/rustman"
storage="$rustman_storage_target/release/rustman-storaged"
iot="$rustman_iot_target/release/rustman-iotd"
simulator="$rustman_core_target/release/rustman-sim"
runner="$rustman_core_target/release/rustman-runner"
script_worker="$rustman_core_target/release/rustman-script-worker"
for executable in "$desktop" "$storage" "$iot" "$simulator" "$runner" "$script_worker"; do
    if [[ ! -x "$executable" ]]; then
        printf 'Required release executable is missing: %s\n' "$executable" >&2
        exit 1
    fi
done

expected_identity=desktop
if [[ "${RUSTMAN_ACCEPTANCE:-0}" == "1" ]]; then expected_identity=acceptance; fi
if [[ "$("$desktop" --build-identity)" != "$expected_identity" ]]; then
    printf 'Desktop build identity does not match the requested package mode. Rebuild first.\n' >&2
    exit 1
fi

rm -rf "$app"
mkdir -p "$macos" "$resources"
install -m 0755 "$desktop" "$macos/Rustman"
install -m 0755 "$storage" "$resources/rustman-storaged"
install -m 0755 "$iot" "$resources/rustman-iotd"
install -m 0755 "$simulator" "$resources/rustman-sim"
install -m 0755 "$runner" "$resources/rustman-runner"
install -m 0755 "$script_worker" "$resources/rustman-script-worker"
install -m 0644 "$root/LICENSE" "$resources/LICENSE"
swift "$root/scripts/rustman/macos-artwork.swift" "$output_root/artwork"
iconutil -c icns "$output_root/artwork/Rustman.iconset" -o "$resources/Rustman.icns"
python3 "$root/scripts/rustman/package_evidence.py" notices "$resources/ThirdParty"

cat > "$contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Rustman</string>
    <key>CFBundleExecutable</key>
    <string>Rustman</string>
    <key>CFBundleIdentifier</key>
    <string>io.rustman.desktop</string>
    <key>CFBundleIconFile</key>
    <string>Rustman.icns</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Rustman</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.3</string>
    <key>CFBundleVersion</key>
    <string>5</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.developer-tools</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
</dict>
</plist>
PLIST

if [[ "${RUSTMAN_ACCEPTANCE:-0}" == "1" ]]; then
    python3 - "$contents" "${RUSTMAN_ACCEPTANCE_WORKSPACE:?Set an isolated acceptance workspace}" <<'PY'
import json
import pathlib
import plistlib
import sys
import uuid

contents = pathlib.Path(sys.argv[1])
workspace = pathlib.Path(sys.argv[2])
if not workspace.is_absolute():
    raise SystemExit("Acceptance workspace must be absolute")
workspace.mkdir(parents=True, exist_ok=True)
workspace = workspace.resolve()
marker = workspace / ".rustman-acceptance"
if marker.exists():
    identity = str(uuid.UUID(marker.read_text().strip()))
else:
    if any(workspace.iterdir()):
        raise SystemExit("Refusing to mark a nonempty workspace as acceptance data")
    identity = str(uuid.uuid4())
    marker.write_text(identity)
(contents / "Resources" / "acceptance.json").write_text(json.dumps({
    "identity": identity, "storage_directory": str(workspace)
}))
plist_path = contents / "Info.plist"
with plist_path.open("rb") as file:
    plist = plistlib.load(file)
plist.update(CFBundleExecutable="RustmanAcceptance",
             CFBundleIdentifier="io.rustman.acceptance." + identity,
             CFBundleName="Rustman Acceptance", CFBundleDisplayName="Rustman Acceptance")
with plist_path.open("wb") as file:
    plistlib.dump(plist, file)
(contents / "MacOS" / "Rustman").rename(contents / "MacOS" / "RustmanAcceptance")
PY
    env -u RUSTMAN_GUI_STORAGE_DIR "$macos/RustmanAcceptance" --check-storage-isolation
else
    # Include the inventory in the bundle seal. CodeResources is created by codesign.
    version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$contents/Info.plist")"
    python3 "$root/scripts/rustman/update_packages.py" marker "$app" "macos-$(uname -m)" "$version"
fi

if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$app"
fi

python3 "$root/scripts/rustman/package_evidence.py" record "$app" --manifest "$output_root/package-provenance.json"
python3 "$root/scripts/rustman/package_evidence.py" verify "$app" --manifest "$output_root/package-provenance.json"
printf '%s\n' "$app"
