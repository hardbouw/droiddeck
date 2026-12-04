#!/usr/bin/env bash
# Builds the Mac app (Release, Apple silicon) from a clean clone of HEAD and commits it zipped to
# releases/mac/ (replacing the older zip), so releases/ is never filled by hand (WP9). Run on
# request only (CLAUDE.md).
#
#   scripts/release-mac.sh          build, verify the signature, commit, push
#   scripts/release-mac.sh --no-push
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
die() { echo "release-mac: $*" >&2; exit 1; }
push=1
[ "${1:-}" = --no-push ] && push=0
[ "$(uname -s)" = Darwin ] || die "run this on the Mac"
[ "$(git rev-parse --abbrev-ref HEAD)" = main ] || die "releases come from main"
git diff --cached --quiet || die "something is staged; commit or unstage it first"
lock="$(git rev-parse --git-dir)/release-mac.lock"
mkdir "$lock" 2>/dev/null || die "another Mac release is running (remove $lock if it isn't)"
work=$(mktemp -d "${TMPDIR:-/tmp}/droiddeck-mac.XXXXXX")
trap 'rm -rf "$lock" "$work"' EXIT
dirty=$(git status --porcelain -- mac core proto Cargo.toml Cargo.lock | grep -v '^??' || true)
[ -z "$dirty" ] || echo "release-mac: warning: uncommitted changes are NOT in this build:
$dirty" >&2

head=$(git rev-parse --short HEAD)
git clone -q "$ROOT" "$work/src"
# The bundled adb and scrcpy-server come from vendor/ (git-ignored).
mkdir -p "$work/src/vendor"
cp -R vendor/platform-tools vendor/scrcpy-server "$work/src/vendor/" 2>/dev/null || die "vendor/platform-tools or vendor/scrcpy-server missing (scripts/fetch-*.sh)"
echo "release-mac: building $head"
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
(cd "$work/src/mac" && xcodebuild -quiet -project DroidDeck.xcodeproj -scheme DroidDeck -configuration Release -derivedDataPath "$work/dd" build)
app="$work/dd/Build/Products/Release/DroidDeck.app"
[ -d "$app" ] || die "no app was built"
codesign --verify --deep --strict "$app" || die "the app's signature doesn't verify"
code=$(git rev-list --count HEAD)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="DroidDeck-$version-$code-mac-arm64.zip"
[ "$(git rev-parse --short HEAD)" = "$head" ] || die "HEAD moved during the build; run again"
rm -f releases/mac/DroidDeck-*.zip
ditto -c -k --keepParent "$app" "releases/mac/$name"
git add -A releases/mac
git commit -q -m "DroidDeck for Mac $version-$code (arm64 zip)

Built from $head with scripts/release-mac.sh; codesign --verify --deep --strict passed." -- releases/mac
echo "release-mac: committed releases/mac/$name"
if [ "$push" = 1 ]; then
  git push -q origin main || die "committed but NOT pushed; run: git push origin main"
  echo "release-mac: pushed"
fi
