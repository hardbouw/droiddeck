#!/usr/bin/env bash
# Download Android SDK Platform-Tools (adb) for this OS into vendor/platform-tools/.
# The download is never committed (vendor/platform-tools/ is git-ignored).
#
# Usage: scripts/fetch-platform-tools.sh [--force]
# PLATFORM_TOOLS_DEST=<dir> puts them elsewhere (scripts/build-rpm.sh keeps the Linux copy apart
# from a Mac checkout's own vendor/platform-tools). PLATFORM_TOOLS_OS=win fetches the Windows
# ones (windows/build.sh).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="${PLATFORM_TOOLS_DEST:-$ROOT/vendor/platform-tools}"

case "${PLATFORM_TOOLS_OS:-$(uname -s)}" in
  Darwin) OS=darwin ;;
  Linux)  OS=linux ;;
  win)    OS=win ;;
  *) echo "Unsupported OS: $(uname -s)" >&2; exit 1 ;;
esac

VERSION=37.0.1
if [[ "$OS" == win && -f "$DEST/adb.exe" && "${1:-}" != "--force" ]] && grep -q "Pkg.Revision=${VERSION}" "$DEST/source.properties" 2>/dev/null; then
  echo "platform-tools for Windows already present"
  exit 0
fi
if [[ -x "$DEST/adb" && "${1:-}" != "--force" ]] && grep -q "Pkg.Revision=${VERSION}" "$DEST/source.properties" 2>/dev/null; then
  echo "platform-tools already present: $("$DEST/adb" version | head -1)"
  echo "(use --force to re-download)"
  exit 0
fi

# B1: a pinned release with its SHA-256, not "latest". To update: change VERSION,
# download the zips, put their `shasum -a 256` here.
case "$OS" in
  darwin) SHA256=ee39ad5967e95c2a07f04dbcbde96b1a0c916ba376096db5d2f498b7727a5d1d ;;
  linux)  SHA256=d230f13842f60f782a8645f9c813f8f845bf36089ea7289f28c48f17979313f1 ;;
esac
URL="https://dl.google.com/android/repository/platform-tools_r${VERSION}-${OS}.zip"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Downloading $URL"
curl -fL --retry 3 -o "$TMP/pt.zip" "$URL"
got=$( (command -v sha256sum >/dev/null && sha256sum "$TMP/pt.zip" || shasum -a 256 "$TMP/pt.zip") | cut -d' ' -f1)
if [[ "$got" != "$SHA256" ]]; then
  echo "platform-tools checksum mismatch: got $got, want $SHA256" >&2
  exit 1
fi
unzip -q "$TMP/pt.zip" -d "$TMP"
mkdir -p "$(dirname "$DEST")"
rm -rf "$DEST"
mv "$TMP/platform-tools" "$DEST"
# macOS: the zip from Google isn't quarantined when fetched with curl, but be safe.
if [[ "$OS" == darwin ]]; then
  xattr -dr com.apple.quarantine "$DEST" 2>/dev/null || true
fi
[[ "$OS" == win ]] && { echo "Installed platform-tools $VERSION for Windows"; exit 0; }
echo "Installed: $("$DEST/adb" version | head -1)"
echo "Licence: $DEST/NOTICE.txt (Android SDK Platform-Tools terms; see NOTICE.txt)"
