# Releases

Built copies of each DroidDeck app, committed so they can be installed by hand. There is no update
server or desktop auto-updater: install a new copy yourself. (The phone app can install a newer APK
that a paired desktop sends over the link, but no desktop app offers that yet.)

| Folder | App | How it's built | How to install |
| --- | --- | --- | --- |
| `linux/` | Fedora (x86_64 RPM) | Every agent runs `scripts/release-linux.sh` on the Mac after a change to the Fedora app (CLAUDE.md): tests and builds in the `fedora-builder:45` container (hardbouw/buildhost), checks it installs, replaces the older RPM here, commits and pushes | On the laptop: `git pull`, then `sudo dnf install ./releases/linux/<rpm>` (a newer build upgrades the installed one) |
| `mac/` | Mac app (Apple silicon zip) | `xcodebuild` Release from a clean clone of `main` (docs/BUILD.md) | Unzip, move to `/Applications`, right-click → Open the first time |
| `windows/` | Windows 11 (x64, one .exe) | `windows/build.sh` on the Mac: tests, then builds in Microsoft's .NET container | Nothing to install: put it anywhere and open it |
| `android/` | Phone companion app (APK) | `scripts/build-apk.sh` from a clean clone of `main` | `adb install -r --user current releases/android/DroidDeck-*.apk` (never uninstall: that wipes the phone's key and every pairing) |
