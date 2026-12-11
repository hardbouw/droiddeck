# Building DroidDeck

Everything builds locally. There is no CI.

| Part | Built on | Verified |
| --- | --- | --- |
| Rust core (`core/`) + tests | Mac, and the `fedora-builder:45` container | ✅ `cargo test` on the Mac; `cargo test --workspace` (Linux FUSE code included) in the container on every RPM build |
| Mac app (`mac/`) | Mac (Xcode) | ✅ builds and launches on the M5 (see "macOS USB access" below) |
| Fedora app (`linux/`) | Mac, in the `fedora-builder:45` container (RPM) | ✅ `scripts/release-linux.sh` builds the RPM, checks it installs in a plain Fedora 45 container, and it runs on the Fedora laptop |
| Companion APK (`android/`) | Mac or Fedora | ✅ debug APK built; end-to-end tested on an Android 15 emulator |
| Clipboard helper (`android/helper/`) | Mac or Fedora (Android SDK) | ✅ the built jar is committed in `core/assets/` |

## 0. One-time downloads (both desktops)

These are git-ignored and never committed:

```bash
scripts/fetch-platform-tools.sh
```

```bash
scripts/fetch-scrcpy-server.sh
```

`fetch-platform-tools.sh` puts Google's `adb` for the current OS in `vendor/platform-tools/`. `fetch-scrcpy-server.sh` puts scrcpy-server v5.0.1 in `vendor/scrcpy-server` and checks its SHA-256.

## 1. Rust core

Install Rust with rustup (Mac: `brew install rustup && rustup default stable`; Fedora: `sudo dnf install rust cargo`, or rustup).

```bash
cargo test -p droiddeck-core
```

`cargo test` at the repo root only covers `core` (it is the workspace's default member). To include the Fedora crate on Fedora, run `cargo test --workspace`.

Command-line tool for quick checks (it uses DroidDeck's private adb server on port 5038):

```bash
cargo run -p droiddeck-core --bin droiddeck-cli -- smoke
```

```bash
cargo run -p droiddeck-core --bin droiddeck-cli -- devices
```

Other commands: `ls <serial> <path>`, `pull`, `push`, `clip`, `install`, `serve`, `pair` and `diag`.

### End-to-end test against a phone or emulator

```bash
cargo run -p droiddeck-core --example e2e -- <serial> android/app/build/outputs/apk/debug/app-debug.apk
```

This uses a throwaway data folder. It checks device info, push/pull, WebDAV, edit in place, both clipboard directions, mirroring, APK install, USB pairing, the TLS link, Wi-Fi files and contacts, and that port 5038 is released afterwards. Result on 17 Nov 2026 (Pixel 9 emulator, Android 15): all checks passed, including app names and icons and Wi-Fi mirroring through screen capture. That run predates the removal of remote control, phone notifications, call alerts and now playing (2026-12-04), so rerun it for a current result. On a real phone, approve the pairing prompt yourself if the automatic tap misses it.

## 2. Mac app (MacBook Air M5)

Requirements: Xcode 27, Rust (above), and `xcodegen` only if you change `mac/project.yml` (`brew install xcodegen`, then `cd mac && xcodegen`). The generated `mac/DroidDeck.xcodeproj` is committed.

```bash
cd mac && xcodebuild -project DroidDeck.xcodeproj -scheme DroidDeck -configuration Release -derivedDataPath ../target/xcode build
```

The app is at `target/xcode/Build/Products/Release/DroidDeck.app`. Copy it to `/Applications`.

What the build does:
- A pre-build phase runs `scripts/build-core-mac.sh`. It builds `libdroiddeck_core.a` for `aarch64-apple-darwin` and regenerates the Swift bindings (UniFFI) in `mac/Generated/`.
- A post-build phase copies `vendor/platform-tools/adb` (with `NOTICE.txt`) and `vendor/scrcpy-server` into `Contents/Resources/`.
- Signing is "Sign to Run Locally" (`CODE_SIGN_IDENTITY = -`). To use the free personal team instead, pick it under Signing & Capabilities in Xcode. App Sandbox is off, because DroidDeck runs adb and `mount_webdav`.
- `Localizable.strings` (English and Afrikaans) are generated from `core/src/i18n.rs` by `scripts/gen-mac-strings.py`. Run it after changing strings.
- App icons (Mac, Fedora, Android) are generated from `artwork/` by `swift scripts/make-icons.swift` (run from the repo root).

### macOS USB access (important)

On macOS 27, the adb server that DroidDeck starts blocks during USB enumeration (inside `IOServiceOpen`) until macOS allows USB accessory access for the **responsible app**. When DroidDeck starts adb, that app is DroidDeck. adb started from Terminal works because Terminal is already allowed.

- On first launch, if macOS asks whether DroidDeck may access USB accessories, choose **Allow**.
- If nothing is asked and the device list stays empty, check System Settings › Privacy & Security for a DroidDeck entry and allow it.
- To debug, create `~/Library/Application Support/DroidDeck/adb-trace` (an empty file). adb then logs to `$TMPDIR/adb.<uid>.log`. Delete the file afterwards.

DroidDeck never touches a system adb on 5037. It quits its own server on 5038 when it quits.

## 3. Fedora app (GNOME on Wayland)

The usual route is the RPM built on the Mac (see *Fedora RPM* below). To build on Fedora itself:

```bash
sudo dnf install gtk4-devel libadwaita-devel rust cargo gcc pkgconf-pkg-config gstreamer1-devel gstreamer1-plugins-base-devel gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav gstreamer1-plugin-gtk4 libmtp fuse3
```

```bash
cargo build --release -p droiddeck-gtk
```

```bash
linux/install.sh
```

`install.sh` installs:
- `~/.local/bin/droiddeck`
- `~/.local/share/applications/za.co.hbit.droiddeck.desktop`
- the app icon
- a Nautilus script, *Scripts › Send to phone (DroidDeck)*
- the bundled `adb` and `scrcpy-server` in `~/.local/share/droiddeck/`

Make sure `~/.local/bin` is on your `PATH`.

### Fedora RPM (built on the Mac)

The laptop doesn't need to build: `scripts/build-rpm.sh` makes an x86_64 Fedora RPM
(`linux/packaging/rpm/droiddeck.spec`) in the `fedora-builder:45` container on the Mac, through
`fbuild` from the private `hardbouw/buildhost` repo:

```bash
scripts/release-linux.sh
```

(tests, builds and checks it from a clean clone of HEAD, then commits the RPM to `releases/linux/`
and pushes; agents run it after every change to the Fedora app, see CLAUDE.md). The build step on
its own is `fbuild . scripts/build-rpm.sh`.

It writes `releases/linux/droiddeck-<version>-<commits>.fc45.x86_64.rpm` (replacing the older one)
with the same files as `install.sh`, under `/usr`: `/usr/bin/droiddeck`, the desktop entry and
icon, and `adb` (Linux platform-tools, fetched into the Cargo target folder so a Mac checkout's own
`vendor/platform-tools` is never replaced), `scrcpy-server` and the Nautilus script in
`/usr/share/droiddeck/`. The app finds `adb` and `scrcpy-server` there as well as in
`~/.local/share/droiddeck/`; `droiddeck --version` prints which ones it would use, and the version it prints (also in About) includes the RPM release, set through `DROIDDECK_RELEASE` in `build-rpm.sh`. On the laptop: `git pull`, then `sudo dnf install ./releases/linux/<rpm>`. The Nautilus
script is per user; after `sudo dnf install`, each user adds it once:

```bash
install -Dm755 /usr/share/droiddeck/send-to-phone.sh ~/.local/share/nautilus/scripts/"Send to phone (DroidDeck)"
```

- **libadwaita 1.6 or newer** is required (`Adw.ButtonRow`, `Adw.Dialog`). Fedora 41 and later have it.
- **Without GStreamer:** `cargo build --release -p droiddeck-gtk --no-default-features` builds the app without the mirroring page.
- **Phone in Files (Nautilus):** by default DroidDeck mounts the phone with FUSE at `~/DroidDeck/<phone name>` and adds a sidebar bookmark (`sudo dnf install fuse3`; the `fuse` cargo feature is on by default). A file is copied from the phone when it is opened and copied back when it is closed after a write, because adb can't seek inside files. Setting `mount_mode` to `webdav`, or a failed FUSE mount, uses the GVfs WebDAV mount instead (`gio mount dav://127.0.0.1:<port>/`). To build without FUSE: `--no-default-features --features mirror`.
- **Clipboard:** GNOME on Wayland doesn't let background apps watch the clipboard. DroidDeck syncs when its window gets focus. For hotkeys, add GNOME custom shortcuts (Settings › Keyboard › Custom Shortcuts) for `droiddeck --push-clipboard` and `droiddeck --pull-clipboard`.
- **Webcam:** needs `v4l2loopback` (see INSTALL.md) and the GStreamer packages above.
- **USB permission:** if the device shows "no permissions", copy `linux/data/51-android.rules` to `/etc/udev/rules.d/` and run `sudo udevadm control --reload`.

## 4. Companion app (Android)

Requirements:
- Android SDK (platform 37, build-tools); AGP 9.5.1, Gradle 9.9.0, Kotlin 2.4.21 (AGP's built-in Kotlin)
- the AboutKit repo checked out next to this one (`../AboutKit`): Gradle includes its `about/` folder as the `:about` module (the shared About page)
- a JDK 17 or 21 that includes `jlink`: `brew install openjdk@21` on the Mac, `sudo dnf install java-21-openjdk-devel` on Fedora. The JetBrains Runtime that comes with some IDEs has no `jlink`, so AGP can't build with it.

Debug build (signed with the debug key):

```bash
cd android && JAVA_HOME=/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home ./gradlew assembleDebug
```

Release build, signed with the Toolify key:

```bash
scripts/build-apk.sh --install
```

`build-apk.sh` reads these from the git-ignored `android/local.properties`, the same way Toolify does:

```
TOOLIFY_ANDROID_KEYSTORE_FILE=/Users/<you>/Documents/AndroidKeys/toolify-release.jks
TOOLIFY_ANDROID_KEYSTORE_PASSWORD=…
TOOLIFY_ANDROID_KEY_ALIAS=…
TOOLIFY_ANDROID_KEY_PASSWORD=…
```

It refuses to build a release without them. The APK is installed and updated with `adb -P 5038 install -r --user current` only (`scripts/build-apk.sh --install` does this). `--user current` matters on Samsung: a plain install also puts a copy in the Dual Messenger profile, which then fights the real app for the link port. Never uninstall it: that wipes the phone's link key and every pairing. A debug build and a release build can't replace each other because their signatures differ, so stay on release builds on the phone.

The link protocol lives in `proto/droiddeck.proto` and is compiled for both sides: Rust uses `prost` + `protox` (no `protoc` install needed), Android uses the protobuf Gradle plugin (javalite).

### Clipboard helper

`android/helper/` is a small dex that runs as the shell user, the way scrcpy-server does. Rebuild it with:

```bash
scripts/build-helper.sh
```

This writes `core/assets/droiddeck-helper.jar`, which is committed so the desktop builds don't need the Android SDK.
