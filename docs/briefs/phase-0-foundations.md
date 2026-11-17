# DroidDeck — Phase 0: Foundations (repo, Rust core, Mac + Fedora device list)

## Context
Personal app only: Hardus's MacBook Air M5 (free Apple ID personal team), Fedora desktop (GNOME on Wayland) and Galaxy S25 Ultra with USB debugging on. It will combine MacDroid-style file access with LinkMyMac-style phone features. No app stores, no update server, no CI of any kind. This phase builds the repo, the shared core and both desktop shells with USB device detection. Read `docs/PLAN.md` first.

## Scope (do only this)
1. Create the private repo. The folder `~/Documents/Coding Projects/DroidDeck` already exists with README.md, .gitignore, THIRD_PARTY_NOTICES.md, docs/PLAN.md and this brief. In it, run `git init -b main`, commit those files, then run `gh repo create hardbouw/droiddeck --private --source=. --push`. Default branch main; commit directly to main, no PRs. Keep and extend the existing README.md, .gitignore and THIRD_PARTY_NOTICES.md rather than replacing them.
2. Layout: `core/` (Rust library crate `droiddeck-core`), `mac/` (Xcode project DroidDeck, SwiftUI), `linux/` (Rust binary crate `droiddeck-gtk`, GTK4 + libadwaita), `android/` (README placeholder only), `scripts/`, `docs/`. Cargo workspace at the root for core and linux.
3. `scripts/fetch-platform-tools.sh` downloads Android platform-tools for the current OS (macOS or Linux) into `vendor/platform-tools/`. Never committed.
4. In `core/`:
   - `AdbServer` starts the bundled adb on a private port (ANDROID_ADB_SERVER_PORT=5038), so it never conflicts with a system adb on 5037. It stops that server on exit.
   - `DeviceTracker` runs `adb track-devices -l` and parses the stream. It keeps a live device list (serial, state device/unauthorized/offline, model, transport) and emits change events.
   - `DeviceInfo` reads ro.product.manufacturer, ro.product.model and ro.build.version.release for entries in `device` state, plus the battery level from `dumpsys battery`.
   - UniFFI bindings are generated for Swift into `mac/`; the GTK app uses the crate directly.
   - Every parser gets unit tests using fixture strings in `core/tests/fixtures/`.
5. Mac app (`mac/`): a SwiftUI MenuBarExtra plus one main window.
   - Device table: name, model, Android version, battery %, connection (USB), state. Clicking a row opens a popup modal with full details.
   - Unauthorized rows show "Accept the USB debugging prompt on the phone".
   - Menu-bar menu: devices with battery %, Open DroidDeck, Quit.
   - Deployment target is the macOS currently on the M5. Sign with the personal team ("Sign to Run Locally" is fine).
6. Fedora app (`linux/`): a GTK4 + libadwaita window with the same table (Gtk.ColumnView), an Adw.Dialog for details and the same unauthorized hint. Add `linux/droiddeck.desktop` and steps for installing to `~/.local/bin`.
7. `docs/BUILD.md`: exact build and run steps for Mac (`xcodebuild`) and Fedora (dnf packages: gtk4-devel, libadwaita-devel, rust, cargo).
8. Spike, report only: on the Mac, check whether a minimal File Provider extension builds, installs and shows in the Finder sidebar with the free personal team. Write the result to `docs/spikes/file-provider-free-team.md` with a clear yes/no, plus the error if no. Record the fallback: a local WebDAV server mounted in Finder.

## Out of scope
File transfer, clipboard, companion app, MTP, mirroring, Android signing. Do not read or touch `~/Documents/AndroidKeys`. No GitHub Actions, no CI config files.

## Acceptance criteria
- `cargo test` passes for the workspace.
- Mac: plugging in the S25 Ultra shows it within 3 s with the correct model, Android version and battery %; unplugging removes it within 3 s.
- Fedora: the GTK app behaves the same.
- The unauthorized state shows the hint, then updates once the prompt is accepted on the phone.
- Quitting either app leaves no DroidDeck adb server on port 5038. Any adb server on 5037 is left untouched.
- The File Provider spike note exists with a clear result.

## Then
Run the tests, fix failures and repeat until green. Commit to main in small logical commits and push. You will be on one machine: build and test the core plus the app for that OS. For the other OS, make sure BUILD.md has exact steps and mark it unverified.

## Report back
- What was built, file by file (paths).
- Test results (commands and output summary).
- Which machine you ran on, what you could not verify (e.g. the other OS, physical-device steps) and why.
- File Provider spike result.
- Commit hashes.
