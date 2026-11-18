#!/usr/bin/env bash
# Builds, checks and commits the Fedora RPM (releases/linux/) from the committed code. Every agent
# runs this on the Mac after a change that reaches the Fedora app (see CLAUDE.md); Hardus pulls on
# the laptop and installs it himself.
#
#   scripts/release-linux.sh            test, build, check, commit the RPM and push
#   scripts/release-linux.sh --no-push  … but leave the commit unpushed
#
# It builds from a clean clone of HEAD (commit your change first), so other sessions' uncommitted
# edits in this checkout never reach the RPM. In the fedora-builder:45 container (hardbouw/buildhost,
# checked out next to this repo): cargo test --workspace, scripts/build-rpm.sh, then the RPM is
# dnf-installed in a plain fedora:45 container and `droiddeck --version` must find adb and
# scrcpy-server in /usr/share/droiddeck. Only releases/linux/ is committed.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
die() { echo "release-linux: $*" >&2; exit 1; }

push=1
[ "${1:-}" = --no-push ] && push=0
[ "$(uname -s)" = Darwin ] || die "run this on the Mac (it drives the fedora-builder container)"
buildhost="$(cd "$ROOT/.." && pwd)/buildhost"
fbuild=$(command -v fbuild || echo "$buildhost/bin/fbuild")
check_rpm=$(command -v check-rpm || echo "$buildhost/bin/check-rpm")
[ -x "$fbuild" ] && [ -x "$check_rpm" ] || die "no buildhost tools: gh repo clone hardbouw/buildhost next to this repo, then ./build-image"
[ "$(git rev-parse --abbrev-ref HEAD)" = main ] || die "releases come from main"
git diff --cached --quiet || die "something is staged; commit or unstage it first"

head=$(git rev-parse --short HEAD)
work=$(mktemp -d "${TMPDIR:-/tmp}/droiddeck-release.XXXXXX")
trap 'rm -rf "$work"' EXIT
git clone -q "$ROOT" "$work/src"
# fbuild names its cache volumes after the origin remote.
git -C "$work/src" remote set-url origin "$(git remote get-url origin)"

echo "release-linux: testing and building $head in fedora-builder:45"
"$fbuild" "$work/src" 'cargo test --workspace --quiet && scripts/build-rpm.sh'
rpm=$(ls "$work"/src/releases/linux/droiddeck-*.rpm 2>/dev/null | head -1)
[ -n "$rpm" ] || die "no RPM was built"
name=$(basename "$rpm")

echo "release-linux: checking $name in a plain fedora:45 container"
out=$("$check_rpm" "$rpm" 2>&1) || { echo "$out" >&2; die "the RPM didn't install or start"; }
grep -q '^adb: /usr/bin/../share/droiddeck/platform-tools/adb' <<< "$out" \
  && grep -q '^scrcpy-server: /usr/bin/../share/droiddeck/scrcpy-server' <<< "$out" \
  || { echo "$out" >&2; die "the installed app doesn't find adb and scrcpy-server in /usr/share/droiddeck"; }

rm -f releases/linux/droiddeck-*.rpm
cp "$rpm" releases/linux/
git add -A releases/linux
version=${name#droiddeck-}; version=${version%.x86_64.rpm}
git commit -q -m "DroidDeck for Fedora $version (x86_64 RPM)

Built in the fedora-builder:45 container from $head (scripts/release-linux.sh):
cargo test --workspace passed; installs and starts headless in a plain fedora:45
container." -- releases/linux
echo "release-linux: committed releases/linux/$name"
if [ "$push" = 1 ]; then
  git push -q origin main && echo "release-linux: pushed; on the laptop: git pull, then sudo dnf install ./releases/linux/$name"
fi
