#!/usr/bin/env bash
# Build the clipboard helper (android/helper) into core/assets/droiddeck-helper.jar.
# Needs the Android SDK (platform android-35+ and build-tools for d8). The
# resulting jar is committed so the desktop apps build without an SDK.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
[[ -d "$SDK" ]] || SDK="$HOME/Android/Sdk"
PLATFORM="$(ls -d "$SDK"/platforms/android-* | sort -V | tail -1)"
BT="$(ls -d "$SDK"/build-tools/* | sort -V | tail -1)"
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT
echo "Using $PLATFORM and $BT"
mkdir -p "$OUT/classes"
SRCS=()
while IFS= read -r -d '' f; do SRCS+=("$f"); done < <(find "$ROOT/android/helper/src" -name '*.java' -print0)
javac --release 11 -cp "$PLATFORM/android.jar" -d "$OUT/classes" "${SRCS[@]}"
CLASSES=()
while IFS= read -r -d '' f; do CLASSES+=("$f"); done < <(find "$OUT/classes" -name '*.class' -print0)
"$BT/d8" --release --min-api 26 --lib "$PLATFORM/android.jar" --output "$OUT" "${CLASSES[@]}"
(cd "$OUT" && zip -q -X helper.jar classes.dex)
cp "$OUT/helper.jar" "$ROOT/core/assets/droiddeck-helper.jar"
echo "Wrote core/assets/droiddeck-helper.jar ($(wc -c < "$ROOT/core/assets/droiddeck-helper.jar") bytes)"
