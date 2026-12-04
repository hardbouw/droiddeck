#!/usr/bin/env bash
# Builds the DroidDeck RPM for Fedora (x86_64) from linux/packaging/rpm/droiddeck.spec.
# Run it on Fedora, or from the Mac in the fedora-builder:45 container (hardbouw/buildhost):
#
#   fbuild ~/Documents/Coding\ Projects/DroidDeck scripts/build-rpm.sh
#
# Output: releases/linux/droiddeck-<version>-<release>.fc45.x86_64.rpm (and $FBUILD_OUT when set),
# committed to the repo; it replaces the older RPM there. <release> is the commit count, so every
# newer build upgrades the installed one (sudo dnf install releases/linux/droiddeck-*.rpm).
#
# Linux platform-tools are fetched by scripts/fetch-platform-tools.sh into the Cargo target
# folder, never into vendor/ (a Mac checkout keeps the macOS adb there); scrcpy-server is
# vendor/scrcpy-server, checked against its pinned SHA-256 by scripts/fetch-scrcpy-server.sh.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
die() { echo "build-rpm: $*" >&2; exit 1; }
[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || die "build on x86_64 Linux (from a Mac: fbuild <repo> scripts/build-rpm.sh)"
for tool in cargo rpmbuild desktop-file-validate curl unzip; do
  command -v "$tool" >/dev/null || die "$tool is missing"
done

target_dir="${CARGO_TARGET_DIR:-$ROOT/target}"
pt="$target_dir/droiddeck-rpm/platform-tools"
# The pinned, checksummed release (B1); the fetch script skips a matching copy.
if ! file -L "$pt/adb" 2>/dev/null | grep -q 'ELF 64-bit.*x86-64'; then
  PLATFORM_TOOLS_DEST="$pt" scripts/fetch-platform-tools.sh --force
else
  PLATFORM_TOOLS_DEST="$pt" scripts/fetch-platform-tools.sh
fi
scripts/fetch-scrcpy-server.sh

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ "$version" =~ ^[0-9]+(\.[0-9]+)*$ ]] || die "bad workspace version '$version'"
# The commit count, so newer builds upgrade; never guess one (a worktree's .git points outside /src).
release=$(git rev-list --count HEAD 2>/dev/null) || die "no git history here; build from a clone or the main checkout"

echo "build-rpm: cargo build (release $version-$release)"
# Built into the app: About, --version and diagnostics show it (DV20).
DROIDDECK_RELEASE="$version-$release" cargo build --release --locked -p droiddeck-gtk

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
stage="$work/stage"
share="$stage/usr/share"
install -Dm755 "$target_dir/release/droiddeck" "$stage/usr/bin/droiddeck"
strip --strip-unneeded "$stage/usr/bin/droiddeck"
install -Dm644 linux/droiddeck.desktop "$share/applications/za.co.hbit.droiddeck.desktop"
desktop-file-validate "$share/applications/za.co.hbit.droiddeck.desktop"
install -Dm644 mac/DroidDeck/Assets.xcassets/AppIcon.appiconset/icon_256x256.png \
  "$share/icons/hicolor/256x256/apps/za.co.hbit.droiddeck.png"
mkdir -p "$share/droiddeck"
# D3: only adb (it needs no libc++.so: `ldd` lists system libraries only); its
# NOTICE.txt goes to the licence folder below.
install -Dm755 "$pt/adb" "$share/droiddeck/platform-tools/adb"
install -m644 vendor/scrcpy-server "$share/droiddeck/scrcpy-server"
install -m755 linux/data/send-to-phone.sh "$share/droiddeck/send-to-phone.sh"
# GNOME Shell extension for background clipboard sync on Wayland (CB5).
ext=droiddeck-clipboard@hbit.co.za
install -Dm644 "linux/gnome-extension/$ext/metadata.json" "$share/gnome-shell/extensions/$ext/metadata.json"
install -Dm644 "linux/gnome-extension/$ext/extension.js" "$share/gnome-shell/extensions/$ext/extension.js"
mkdir -p "$share/licenses/droiddeck"
install -m644 THIRD_PARTY_NOTICES.md "$share/licenses/droiddeck/THIRD_PARTY_NOTICES.md"
install -m644 "$pt/NOTICE.txt" "$share/licenses/droiddeck/platform-tools-NOTICE.txt"
[ -d licenses ] && cp -r licenses "$share/licenses/droiddeck/licenses"

top="$work/rpm"
mkdir -p "$top"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
rpmbuild --quiet -bb linux/packaging/rpm/droiddeck.spec \
  --define "_topdir $top" --define "dd_stage $stage" \
  --define "dd_version $version" --define "dd_release $release" \
  --define "dd_date $(LC_ALL=C date -u '+%a %b %d %Y')"

mkdir -p releases/linux
rm -f releases/linux/droiddeck-*.rpm
for rpm in "$top"/RPMS/x86_64/*.rpm; do
  cp -f "$rpm" releases/linux/
  [ -n "${FBUILD_OUT:-}" ] && cp -f "$rpm" "$FBUILD_OUT/"
  echo "build-rpm: releases/linux/$(basename "$rpm") ($("$pt/adb" version | sed -n 's/^Version //p' | head -1) adb)"
done
echo "build-rpm: the Nautilus script, once per user:"
echo '  install -Dm755 /usr/share/droiddeck/send-to-phone.sh ~/.local/share/nautilus/scripts/"Send to phone (DroidDeck)"'
