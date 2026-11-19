# Releases

Built copies of each DroidDeck app, committed so they can be installed by hand. There is no update
server or in-app updater yet: install a new copy yourself.

| Folder | App | How it's built | How to install |
| --- | --- | --- | --- |
| `linux/` | Fedora (x86_64 RPM) | Every agent runs `scripts/release-linux.sh` on the Mac after a change to the Fedora app (CLAUDE.md): tests and builds in the `fedora-builder:45` container (hardbouw/buildhost), checks it installs, replaces the older RPM here, commits and pushes | `sudo dnf install releases/linux/droiddeck-*.rpm` (a newer build upgrades the installed one) |
| `mac/` | Mac app (Apple silicon zip) | `xcodebuild` Release from a clean clone of `main` (docs/BUILD.md) | Unzip, move to `/Applications`, right-click → Open the first time |
| `windows/` | Windows | On hold until Hardus starts it: no Windows app is built | — |
| `android/` | Phone companion app (APK) | `scripts/build-apk.sh` from a clean clone of `main` | `adb install -r --user current releases/android/DroidDeck-*.apk` |
