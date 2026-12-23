#!/usr/bin/env bash
# Builds the phone app from a clean clone of HEAD and commits it to releases/android/ (replacing
# the older APK), so releases/ is never filled by hand (WP9). Run on request only (CLAUDE.md).
#
#   scripts/release-android.sh          build, commit, push
#   scripts/release-android.sh --no-push
#
# Signing comes from android/local.properties of this checkout (git-ignored, copied into the
# clone and deleted with it). Install on the phone with
#   vendor/platform-tools/adb -P 5038 install -r --user current releases/android/<apk>
# never uninstall first: that deletes the phone's key and every pairing.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
die() { echo "release-android: $*" >&2; exit 1; }
push=1
[ "${1:-}" = --no-push ] && push=0
[ "$(git rev-parse --abbrev-ref HEAD)" = main ] || die "releases come from main"
git diff --cached --quiet || die "something is staged; commit or unstage it first"
[ -f android/local.properties ] || die "android/local.properties (signing) is missing"
lock="$(git rev-parse --git-dir)/release-android.lock"
mkdir "$lock" 2>/dev/null || die "another Android release is running (remove $lock if it isn't)"
work=$(mktemp -d "${TMPDIR:-/tmp}/droiddeck-apk.XXXXXX")
trap 'rm -rf "$lock" "$work"' EXIT
dirty=$(git status --porcelain -- android proto | grep -v '^??' || true)
[ -z "$dirty" ] || echo "release-android: warning: uncommitted changes are NOT in this build:
$dirty" >&2

head=$(git rev-parse --short HEAD)
git clone -q "$ROOT" "$work/src"
cp android/local.properties "$work/src/android/local.properties"
# android/settings.gradle.kts includes ../../AboutKit/about: put this Mac's AboutKit beside the clone.
[ -d "$ROOT/../AboutKit/about" ] || die "AboutKit is missing next to this repo"
ln -s "$(cd "$ROOT/../AboutKit" && pwd)" "$work/AboutKit"
echo "release-android: building $head"
"$work/src/scripts/build-apk.sh"
code=$(git rev-list --count HEAD)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="DroidDeck-$version-$code.apk"
[ "$(git rev-parse --short HEAD)" = "$head" ] || die "HEAD moved during the build; run again"
rm -f releases/android/DroidDeck-*.apk
cp "$work/src/android/app/build/outputs/apk/release/app-release.apk" "releases/android/$name"
git add -A releases/android
git commit -q -m "DroidDeck phone app $version-$code (APK)

Built from $head with scripts/release-android.sh (signed release)." -- releases/android
echo "release-android: committed releases/android/$name"
if [ "$push" = 1 ]; then
  git push -q origin main || die "committed but NOT pushed; run: git push origin main"
  echo "release-android: pushed"
fi
