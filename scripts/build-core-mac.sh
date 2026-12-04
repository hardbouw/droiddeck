#!/usr/bin/env bash
# Build droiddeck-core as a static library for the Mac app and generate the
# Swift bindings (UniFFI) into mac/Generated/. Called by Xcode's pre-build
# phase, or run by hand.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
PROFILE="${1:-release}"
TARGET="aarch64-apple-darwin"
cd "$ROOT"
# Xcode exports many build variables (SDKROOT, CC, *_DEPLOYMENT_TARGET…) that
# confuse cargo build scripts. Run cargo in a clean environment.
CLEAN=(env -i HOME="$HOME" PATH="$PATH" USER="${USER:-}" TMPDIR="${TMPDIR:-/tmp}"
  SDKROOT="$(/usr/bin/xcrun --sdk macosx --show-sdk-path)" MACOSX_DEPLOYMENT_TARGET=27.0)
CARGO_FLAGS=(-p droiddeck-core --lib --target "$TARGET" --locked)
[[ "$PROFILE" == release ]] && CARGO_FLAGS+=(--release)
"${CLEAN[@]}" cargo build "${CARGO_FLAGS[@]}"
LIB="$ROOT/target/$TARGET/$PROFILE/libdroiddeck_core.a"
mkdir -p "$ROOT/mac/Generated" "$ROOT/target/mac"
cp "$LIB" "$ROOT/target/mac/libdroiddeck_core.a"
"${CLEAN[@]}" cargo run -q --locked -p droiddeck-core --features bindgen --bin uniffi-bindgen -- \
  generate --library "$LIB" --language swift --out-dir "$ROOT/mac/Generated" --no-format
# Xcode wants the module map named module.modulemap
mv -f "$ROOT/mac/Generated/droiddeck_coreFFI.modulemap" "$ROOT/mac/Generated/module.modulemap"
echo "core built ($PROFILE) → target/mac/libdroiddeck_core.a; bindings in mac/Generated"
