#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
source "$root/scripts/rustman/paths.sh"

"$root/scripts/rustman/verify-quality.sh" all

cargo build --manifest-path rustman-storage/Cargo.toml --locked --bin rustman-storaged
storage="$rustman_storage_target/debug/rustman-storaged"
RUSTMAN_STORAGED_TEST_BIN="$storage" \
    cargo test --manifest-path rustman-core/Cargo.toml -p rustman-infrastructure \
    --test '*' --all-features --locked -- --include-ignored --test-threads=1
RUSTMAN_STORAGED_TEST_BIN="$storage" \
    cargo test --manifest-path rustman-core/Cargo.toml -p rustman-runner \
    --locked --test headless -- --ignored

"$root/scripts/rustman/build-release.sh"

# An independent Go client is an optional test tool, never a product dependency.
if command -v grpcurl >/dev/null 2>&1; then
    RUSTMAN_GRPCURL="$(command -v grpcurl)" cargo test \
        --manifest-path rustman-core/Cargo.toml -p rustman-network --all-features \
        --locked --test grpc grpcurl_interoperates -- --ignored
else
    printf 'Independent grpcurl interoperability check not run: grpcurl is unavailable.\n'
fi

if [[ "$(uname -s)" == "Darwin" ]]; then
    RUSTMAN_SKIP_BUILD=1 "$root/scripts/rustman/package-macos.sh"
    app="$RUSTMAN_PACKAGE_DIR/Rustman.app"
    plutil -lint "$app/Contents/Info.plist"
    codesign --verify --deep --strict "$app"
    test -x "$app/Contents/MacOS/Rustman"
    test -x "$app/Contents/Resources/rustman-storaged"
    test -x "$app/Contents/Resources/rustman-iotd"
    test -x "$app/Contents/Resources/rustman-sim"
    test -x "$app/Contents/Resources/rustman-runner"
    test -x "$app/Contents/Resources/rustman-script-worker"
    test -f "$app/Contents/Resources/LICENSE"
    test -f "$app/Contents/Resources/ThirdParty/inventory.json"
    test -s "$app/Contents/Resources/ThirdParty/Protocol-Parser-MIT.txt"
    test -s "$app/Contents/Resources/ThirdParty/Spec-Engine-MIT.txt"
    python3 "$root/scripts/rustman/package_evidence.py" verify "$app" \
        --manifest "$RUSTMAN_PACKAGE_DIR/package-provenance.json"
    "$root/scripts/rustman/verify-packaged-workflow.sh" "$app"
fi

if command -v otool >/dev/null 2>&1; then
    if otool -L "$rustman_desktop_target/release/rustman" \
        | grep -Ei 'lib(ssl|crypto)|openssl|aws-lc|boringssl'; then
        printf 'A prohibited foreign TLS library is linked by Rustman.\n' >&2
        exit 1
    fi
fi

printf 'Rustman release verification passed.\n'
