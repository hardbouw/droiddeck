# DroidDeck

Personal Android ↔ desktop link app for Hardus's own devices: MacBook Air M5, Fedora desktop (GNOME on Wayland) and Galaxy S25 Ultra.

It combines MacDroid-style file access (phone in Finder / Nautilus) with LinkMyMac-style phone features (clipboard, mirroring, photos, apps and more). There are no app stores, accounts, cloud services, update servers or desktop auto-updates (the phone app can install a newer build that a paired desktop sends it, but no desktop app offers that yet). Everything stays on USB or the local network.

## Status

Phases 0–5 are built. Verification status:
- Rust core: `cargo test -p droiddeck-core` passes.
- Mac app: builds and runs.
- Companion APK: builds. The end-to-end suite (`core/examples/e2e.rs`) passed against an Android 15 emulator on 17 Nov 2026; it has changed since (remote control, phone notifications, call alerts and now playing were removed on 2026-12-04), so rerun it before relying on that result.
- Fedora app: built as an RPM on the Mac (`scripts/release-linux.sh`) and installed on the Fedora laptop.
- Not yet tested on the physical S25 Ultra.
- On-phone agent (D6, 2026-12-04): builds; agent control switch and the Claude API call checked on the Android 15 emulator (with an invalid key). A full run with a real key is not yet tested.

See [docs/BUILD.md](docs/BUILD.md) for what was verified where.

- Plan: [docs/PLAN.md](docs/PLAN.md). The live version is the Claude doc "DroidDeck – Combined Android ↔ Mac App Plan".
- Build: [docs/BUILD.md](docs/BUILD.md) · Setup: [docs/INSTALL.md](docs/INSTALL.md) · Spike: [docs/spikes/file-provider-free-team.md](docs/spikes/file-provider-free-team.md)
- Phase 0 brief: [docs/briefs/phase-0-foundations.md](docs/briefs/phase-0-foundations.md)

## Layout

| Folder | What |
| --- | --- |
| `core/` | Rust library `droiddeck-core`: adb control, device tracking, transfers, clipboard helper, link protocol |
| `mac/` | SwiftUI menu-bar app (core via UniFFI) |
| `linux/` | GTK4 + libadwaita app for Fedora (core linked directly), `.desktop` file, `install.sh`, RPM spec (`linux/packaging/rpm/`) |
| `android/` | Kotlin companion app + the shell-user clipboard helper; `agent/` is the on-phone agent (D6) |
| `proto/` | Link protocol (`droiddeck.proto`), shared by Rust and Kotlin |
| `scripts/` | Local build helpers: fetch platform-tools / scrcpy-server, build core for Mac, helper, signed APK, Fedora RPM (`release-linux.sh`) |
| `licenses/` | Licence texts for bundled components (also shown on the About page) |
| `about-page.json`, `about-app.json`, `about-icon.png` | The shared About page (from `../AboutKit`): this app's changelog and licences, and its entry in every app's apps list. See CLAUDE.md |
| `mac/DroidDeck/About/`, `mac/AboutBundle/`, `linux/aboutkit/` | AboutKit's SwiftUI and GTK code and data, copied in by `aboutkit.py sync`; don't edit here |
| `docs/` | Plan, briefs, build and install notes, spike results |

## Rules

- Builds, tests and installs run locally. No GitHub Actions or any CI.
- Commit directly to `main`.
- The Android app is signed with the existing Toolify keystore at `~/Documents/AndroidKeys/toolify-release.jks`. Gradle reads the path from `TOOLIFY_ANDROID_KEYSTORE_FILE` in the git-ignored `android/local.properties`, the same as Toolify. The keystore, its `.base64` copy and `local.properties` never go in this repo.
- The APK is installed and updated with `adb -P 5038 install -r --user current` only (`scripts/build-apk.sh --install`). Never uninstall it: that wipes the phone's link key and every pairing.
