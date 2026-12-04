#!/usr/bin/env bash
# Build and install DroidDeck for the current user on Fedora (GNOME).
# Installs: ~/.local/bin/droiddeck, the .desktop file, icon, Nautilus script,
# and bundled adb + scrcpy-server in ~/.local/share/droiddeck/.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
[[ -x vendor/platform-tools/adb ]] || scripts/fetch-platform-tools.sh
[[ -f vendor/scrcpy-server ]] || scripts/fetch-scrcpy-server.sh
cargo build --release -p droiddeck-gtk
BIN="$HOME/.local/bin"
SHARE="$HOME/.local/share"
mkdir -p "$BIN" "$SHARE/applications" "$SHARE/icons/hicolor/256x256/apps" "$SHARE/droiddeck" "$SHARE/nautilus/scripts"
install -m 755 target/release/droiddeck "$BIN/droiddeck"
rm -rf "$SHARE/droiddeck/platform-tools"
cp -r vendor/platform-tools "$SHARE/droiddeck/platform-tools"
cp vendor/scrcpy-server "$SHARE/droiddeck/scrcpy-server"
install -m 644 linux/droiddeck.desktop "$SHARE/applications/za.co.hbit.droiddeck.desktop"
install -m 644 mac/DroidDeck/Assets.xcassets/AppIcon.appiconset/icon_256x256.png "$SHARE/icons/hicolor/256x256/apps/za.co.hbit.droiddeck.png"
install -m 755 linux/data/send-to-phone.sh "$SHARE/nautilus/scripts/Send to phone (DroidDeck)"
EXT=droiddeck-clipboard@hbit.co.za
mkdir -p "$SHARE/gnome-shell/extensions/$EXT"
install -m 644 "linux/gnome-extension/$EXT/metadata.json" "linux/gnome-extension/$EXT/extension.js" "$SHARE/gnome-shell/extensions/$EXT/"
update-desktop-database "$SHARE/applications" 2>/dev/null || true
gtk-update-icon-cache "$SHARE/icons/hicolor" 2>/dev/null || true
echo "Installed. Make sure ~/.local/bin is on PATH, then start DroidDeck from Activities."
echo "Background clipboard sync: gnome-extensions enable $EXT (log out and back in once first)."
echo "Clipboard hotkeys: Settings › Keyboard › Custom Shortcuts →"
echo "  'droiddeck --push-clipboard'  and  'droiddeck --pull-clipboard'"
