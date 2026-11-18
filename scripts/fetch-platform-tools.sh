#!/usr/bin/env bash
# Download Android SDK Platform-Tools (adb) for this OS into vendor/platform-tools/.
# The download is never committed (vendor/platform-tools/ is git-ignored).
#
# Usage: scripts/fetch-platform-tools.sh [--force]
# PLATFORM_TOOLS_DEST=<dir> puts them elsewhere (scripts/build-rpm.sh keeps the Linux copy apart
# from a Mac checkout's own vendor/platform-tools).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="${PLATFORM_TOOLS_DEST:-$ROOT/vendor/platform-tools}"

case "$(uname -s)" in
  Darwin) OS=darwin ;;
  Linux)  OS=linux ;;
  *) echo "Unsupported OS: $(uname -s)" >&2; exit 1 ;;
esac

if [[ -x "$DEST/adb" && "${1:-}" != "--force" ]]; then
  echo "platform-tools already present: $("$DEST/adb" version | head -1)"
  echo "(use --force to re-download)"
  exit 0
fi

URL="https://dl.google.com/android/repository/platform-tools-latest-${OS}.zip"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Downloading $URL"
curl -fL --retry 3 -o "$TMP/pt.zip" "$URL"
unzip -q "$TMP/pt.zip" -d "$TMP"
mkdir -p "$(dirname "$DEST")"
rm -rf "$DEST"
mv "$TMP/platform-tools" "$DEST"
# macOS: the zip from Google isn't quarantined when fetched with curl, but be safe.
if [[ "$OS" == darwin ]]; then
  xattr -dr com.apple.quarantine "$DEST" 2>/dev/null || true
fi
echo "Installed: $("$DEST/adb" version | head -1)"
echo "Licence: $DEST/NOTICE.txt (Apache 2.0)"
