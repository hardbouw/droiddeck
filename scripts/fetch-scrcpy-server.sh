#!/usr/bin/env bash
# Download the pinned scrcpy-server (Apache 2.0) into vendor/scrcpy-server.
# DroidDeck runs it over adb for screen mirroring and remote control.
# Never committed (vendor/ is git-ignored).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="5.0.1"   # keep in sync with SCRCPY_VERSION in core/src/mirror.rs
SHA256="764eb6f79811d5211fe9df341120882ba9994c7a61b897d7bf3fb662e53bc536"
DEST="$ROOT/vendor/scrcpy-server"
URL="https://github.com/Genymobile/scrcpy/releases/download/v${VERSION}/scrcpy-server-v${VERSION}"

check() { [[ "$(shasum -a 256 "$1" 2>/dev/null || sha256sum "$1")" == "$SHA256"* ]]; }

if [[ -f "$DEST" ]] && check "$DEST"; then
  echo "scrcpy-server v$VERSION already present"
  exit 0
fi
mkdir -p "$ROOT/vendor"
TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT
echo "Downloading $URL"
curl -fsSL --retry 3 -o "$TMP" "$URL"
if ! check "$TMP"; then
  echo "Checksum mismatch for scrcpy-server v$VERSION" >&2
  exit 1
fi
mv "$TMP" "$DEST"
trap - EXIT
echo "Installed vendor/scrcpy-server (v$VERSION)"
