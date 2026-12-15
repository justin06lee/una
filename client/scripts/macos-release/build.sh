#!/bin/bash
# Build an unsigned universal (arm64 + x86_64) Una.app on any Mac with rust,
# bun and tauri-cli. Signing happens on the Mac with the Developer ID: see
# sign.sh and docs/releasing.md.
#   build.sh [OUT_DIR]  ->  OUT_DIR/Una.app (default: dist/macos)
set -euo pipefail
cd "$(dirname "$0")/../.."
out=${1:-dist/macos}
rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
command -v cargo-tauri >/dev/null || cargo install tauri-cli --version '^2' --locked
(cd apps/desktop/ui && bun install --frozen-lockfile)
cargo tauri build --target universal-apple-darwin --bundles app
app=target/universal-apple-darwin/release/bundle/macos/Una.app
lipo -archs "$app/Contents/MacOS/una-desktop"
mkdir -p "$out" && rm -rf "$out/Una.app"
ditto "$app" "$out/Una.app"
echo "built $out/Una.app ($(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$out/Una.app/Contents/Info.plist"))"
