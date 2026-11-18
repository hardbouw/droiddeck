# Releases

Built copies of each DroidDeck app, committed so they can be installed by hand. There is no update
server or in-app updater yet: install a new copy yourself.

| Folder | App | How it's built | How to install |
| --- | --- | --- | --- |
| `linux/` | Fedora (x86_64 RPM) | Every agent runs `scripts/release-linux.sh` on the Mac after a change to the Fedora app (CLAUDE.md): tests and builds in the `fedora-builder:45` container (hardbouw/buildhost), checks it installs, replaces the older RPM here, commits and pushes | `sudo dnf install releases/linux/droiddeck-*.rpm` (a newer build upgrades the installed one) |
| `mac/` | Mac app | Not published here yet (built locally with Xcode, see docs/BUILD.md) | — |
| `windows/` | Windows | Placeholder: there is no Windows app yet; a plan comes later | — |
| `android/` | Phone companion app | Not published here yet (`scripts/build-apk.sh`, installed with `adb install -r`) | — |
