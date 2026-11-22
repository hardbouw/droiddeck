#!/usr/bin/env bash
# Build the signed release APK of the DroidDeck companion and (optionally)
# install it with `adb install -r --user current`.
#
#   scripts/build-apk.sh            build android/app/build/outputs/apk/release/app-release.apk
#   scripts/build-apk.sh --install  …and install on the connected phone
#
# Signing uses the Toolify keystore, exactly like Toolify: put these in the
# git-ignored android/local.properties (or the environment):
#   TOOLIFY_ANDROID_KEYSTORE_FILE=/Users/<you>/Documents/AndroidKeys/toolify-release.jks
#   TOOLIFY_ANDROID_KEYSTORE_PASSWORD=…
#   TOOLIFY_ANDROID_KEY_ALIAS=…
#   TOOLIFY_ANDROID_KEY_PASSWORD=…
# The keystore never goes in this repo.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT/android"

# Gradle needs a full JDK 17–21 (with jlink). Prefer Homebrew's openjdk@21 on the Mac.
if [[ -z "${JAVA_HOME:-}" || ! -x "${JAVA_HOME}/bin/jlink" ]]; then
  for c in /opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home /usr/lib/jvm/java-21-openjdk /usr/lib/jvm/java-17-openjdk; do
    if [[ -x "$c/bin/jlink" ]]; then export JAVA_HOME="$c"; break; fi
  done
fi
[[ -x "${JAVA_HOME:-/nonexistent}/bin/jlink" ]] || { echo "Need a JDK 17/21 with jlink (brew install openjdk@21 / dnf install java-21-openjdk-devel)" >&2; exit 1; }

if [[ ! -f local.properties ]] || ! grep -q '^sdk.dir=' local.properties; then
  SDK="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
  [[ -d "$SDK" ]] || SDK="$HOME/Android/Sdk"
  echo "sdk.dir=$SDK" >> local.properties
fi
if ! grep -q '^TOOLIFY_ANDROID_KEYSTORE_FILE=' local.properties && [[ -z "${TOOLIFY_ANDROID_KEYSTORE_FILE:-}" ]]; then
  echo "Signing not configured: add TOOLIFY_ANDROID_KEYSTORE_FILE/PASSWORD/KEY_ALIAS/KEY_PASSWORD to android/local.properties" >&2
  exit 1
fi

# Version code = commit count, version name = core version (override in local.properties).
if git -C "$ROOT" rev-parse >/dev/null 2>&1; then
  export DROIDDECK_VERSION_CODE="${DROIDDECK_VERSION_CODE:-$(git -C "$ROOT" rev-list --count HEAD)}"
fi
export DROIDDECK_VERSION_NAME="${DROIDDECK_VERSION_NAME:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)}"

./gradlew --no-daemon assembleRelease
APK="$ROOT/android/app/build/outputs/apk/release/app-release.apk"
"${ANDROID_HOME:-$HOME/Library/Android/sdk}/build-tools/$(ls "${ANDROID_HOME:-$HOME/Library/Android/sdk}/build-tools" | sort -V | tail -1)/apksigner" verify --print-certs "$APK" | head -3 || true
echo "Built $APK"

if [[ "${1:-}" == "--install" ]]; then
  ADB="$ROOT/vendor/platform-tools/adb"
  [[ -x "$ADB" ]] || ADB=adb
  # DroidDeck's private adb server (port 5038), so the app's own server keeps the USB
  # interface. `--user current` keeps Samsung's Dual Messenger profile from getting a copy.
  "$ADB" -P 5038 install -r --user current "$APK"
fi
