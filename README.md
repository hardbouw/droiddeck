# DroidDeck

Your Android phone on your Mac, Windows or Fedora computer: files, clipboard, photos, mirroring and more, over USB or your own network.

## Description

DroidDeck links an Android phone to a Mac, a Windows PC or a Fedora (GNOME) desktop. It combines file access (the phone appears in Finder, File Explorer or Files) with phone features such as clipboard sync, photos, contacts, screen mirroring and the phone as a webcam. There are no accounts, cloud services or update servers: everything stays on USB or your local network.

## Download

All four apps are in the [latest release](https://github.com/hardbouw/droiddeck/releases/latest):

| Platform | Download |
|---|---|
| Mac (Apple silicon) | [DroidDeck-0.1.0-84-mac-arm64.zip](https://github.com/hardbouw/droiddeck/releases/download/v0.1.0-89/DroidDeck-0.1.0-84-mac-arm64.zip) (15 MB) |
| Windows 11 (64-bit; Windows 10 not tested) | [DroidDeck-0.1.0-89-windows-x64.exe](https://github.com/hardbouw/droiddeck/releases/download/v0.1.0-89/DroidDeck-0.1.0-89-windows-x64.exe) (79 MB) |
| Fedora 45 (x86_64) | [droiddeck-0.1.0-89.fc45.x86_64.rpm](https://github.com/hardbouw/droiddeck/releases/download/v0.1.0-89/droiddeck-0.1.0-89.fc45.x86_64.rpm) (9 MB) |
| Android phone companion | [DroidDeck-0.1.0-85.apk](https://github.com/hardbouw/droiddeck/releases/download/v0.1.0-89/DroidDeck-0.1.0-85.apk) (96 MB) |

The same builds are also committed in `releases/`. See Deployment notes for installing.

## Features

**Connection**
- Uses the fastest link to the phone: USB, then Wi-Fi adb, then the companion link. Each phone appears once, and switching between USB and Wi-Fi is automatic.
- Optional wireless adb pairing, and a speed test that compares cables and networks (latency, upload and download; USB link speed or Wi-Fi band and rate are recorded with each run).

**Files**
- Browse the phone's files, push and pull, drag files in and out, and send files from the file manager (Finder service on the Mac, Nautilus script on Fedora; on Windows, drop them on the window).
- Open the phone as a normal folder: WebDAV in Finder on the Mac; a drive letter in File Explorer on Windows (Windows copies files up to 50 MB there; use the Files page for bigger ones); on Fedora a FUSE mount at `~/DroidDeck/<phone name>`, with a GVfs WebDAV fallback.
- Folder sync with a review step (deletions are only proposed, never applied without approval) and phone-to-desktop auto-import.
- MTP devices (such as e-readers or action cameras) through libmtp, opt-in (Mac and Fedora; Windows shows them itself).

**Clipboard**
- Text clipboard sync both ways, with hotkeys on the Mac and Windows and `--push-clipboard` / `--pull-clipboard` on Fedora, and an optional GNOME extension for background sync.

**Phone**
- Photos gallery with full-size view, cached originals and video playback.
- Apps manager: list, install, update, uninstall and back up APKs.
- Contacts list and vCard export, and a transfers list.
- Screen mirroring, view only, over adb or over Wi-Fi through the companion app.
- Phone as a webcam (Fedora, with v4l2loopback; Mac shows a preview and saves photos and videos; not on Windows).
- Find my phone, "Send to desktop" share target.

**Companion app (Android)**
- TLS 1.3 link between phone and desktop, with certificates pinned at pairing (pairing over USB or by QR code).
- Wi-Fi file access, contacts, clipboard tile and a self-update that installs a newer APK sent by a paired desktop.
- Optional on-phone agent: you give it a task and it calls the Claude API directly from the phone, acting through an Accessibility service that is off by default.

**General**
- English and Afrikaans, on the desktop apps and the phone app.

## Screenshots
**Mac**

![Devices, with a phone connected](docs/screenshots/mac-devices.png)

![Browsing the phone's files](docs/screenshots/mac-files.png)

**Windows**

![DroidDeck on Windows, with a phone connected](docs/screenshots/windows-devices.png)

![Browsing the phone's files on Windows](docs/screenshots/windows-files.png)

**Android companion app**

<img src="docs/screenshots/android-companion.png" alt="Android companion app" width="270">

Captured with the Android emulator as the phone.

## Project structure

```
droiddeck/
├── core/             # Rust library droiddeck-core: adb control, device tracking, transfers, link protocol
│   ├── src/          # adb/, files, photos, clipboard, mirror, sync, webdav, fusefs, mtp, speedtest, link/
│   └── assets/       # Prebuilt clipboard helper jar
├── mac/              # SwiftUI menu-bar app (core through UniFFI)
│   ├── DroidDeck/    # Views, app model, hotkeys, English and Afrikaans strings
│   └── project.yml   # XcodeGen spec (the generated .xcodeproj is committed)
├── windows/          # WPF app for Windows (core as a DLL through UniFFI)
│   ├── App/          # Views, app model, mirroring, texts
│   ├── Tests/        # Unit tests
│   └── build.sh      # Builds and tests the .exe on the Mac
├── linux/            # GTK 4 and libadwaita app for Fedora
│   ├── src/          # Pages, mirror, webcam
│   ├── packaging/rpm/# RPM spec
│   ├── gnome-extension/ # Background clipboard extension
│   └── install.sh    # Installs under ~/.local
├── android/          # Kotlin companion app
│   ├── app/          # Link service, pairing, mirroring, agent
│   └── helper/       # Shell-user clipboard helper (dex)
├── proto/            # droiddeck.proto, the link protocol shared by Rust and Kotlin
├── scripts/          # Build helpers: fetch adb and scrcpy-server, build APK, RPM and release scripts
├── releases/         # Built copies (APK, RPM, Mac zip, Windows exe)
├── docs/             # Plan, build and install notes
└── licenses/         # Licence texts for bundled components
```

## Tech stack

- **Core**: Rust (edition 2021), `rusqlite`, `rustls`, `prost` (protocol buffers), `mdns-sd`, `uniffi` 0.29, `fuser` (optional FUSE). Version 0.1.0.
- **Mac**: SwiftUI with the core linked through UniFFI; macOS 27 deployment target. Version 0.1.0.
- **Windows**: C# and WPF on .NET 10, with the core as a DLL; video through Windows' Media Foundation. Version 0.1.0.
- **Fedora**: Rust with `gtk4` 0.9 (GTK 4.12 floor) and `libadwaita` 0.7 (libadwaita 1.6 or newer required), optional GStreamer 0.23 for mirroring. Version 0.1.0.
- **Android**: Kotlin 2.0.21, Jetpack Compose (BOM 2024.12.01) with Material 3, CameraX and ML Kit barcode scanning for QR pairing, Anthropic Java SDK 3.17.0, protobuf-javalite 3.25.5; Android Gradle Plugin 8.13.2, Gradle 8.13; compileSdk and targetSdk 35, minSdk 33 (Android 13). Version name 0.1.0; the version code is the git commit count.
- **Bundled**: Google's adb (Platform-Tools) and scrcpy-server v5.0.1, both Apache 2.0.

## Build & run locally

Everything builds locally; there is no CI. One-time downloads for the Mac and Fedora (git-ignored):

```sh
scripts/fetch-platform-tools.sh
```

```sh
scripts/fetch-scrcpy-server.sh
```

**Rust core** (Rust via rustup; on Fedora `sudo dnf install rust cargo`):

```sh
cargo test -p droiddeck-core
```

```sh
cargo run -p droiddeck-core --bin droiddeck-cli -- devices
```

**Mac app** (Xcode 27 and Rust; `xcodegen` only if you change `mac/project.yml`):

```sh
cd mac && xcodebuild -project DroidDeck.xcodeproj -scheme DroidDeck -configuration Release -derivedDataPath ../target/xcode build
```

The app is at `target/xcode/Build/Products/Release/DroidDeck.app`. A pre-build phase builds the core for Apple silicon and regenerates the Swift bindings.

**Windows app** (built on the Mac; needs Docker, zig, `cargo-zigbuild` and the Rust target `x86_64-pc-windows-gnu`; it fetches adb and scrcpy-server itself):

```sh
windows/build.sh
```

**Fedora app** (GNOME on Wayland; run these on Fedora):

```sh
sudo dnf install gtk4-devel libadwaita-devel rust cargo gcc pkgconf-pkg-config gstreamer1-devel gstreamer1-plugins-base-devel gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav gstreamer1-plugin-gtk4 libmtp fuse3
```

```sh
cargo build --release -p droiddeck-gtk
```

```sh
linux/install.sh
```

**Android companion app** (Android SDK platform 35 and a JDK 17 or 21 that includes `jlink`):

```sh
cd android && ./gradlew assembleDebug
```

```sh
scripts/build-apk.sh --install
```

The second command builds the release APK and installs it with `adb -P 5038 install -r --user current`. The release key is read from `android/local.properties` or from environment variables of the same names: `TOOLIFY_ANDROID_KEYSTORE_FILE`, `TOOLIFY_ANDROID_KEYSTORE_PASSWORD`, `TOOLIFY_ANDROID_KEY_ALIAS` and `TOOLIFY_ANDROID_KEY_PASSWORD`. The keystore and `local.properties` are git-ignored and never in the repo, and a release build refuses to run without them. A debug build and a release build cannot replace each other, so stay on release builds on the phone.

## Deployment notes

- **Fedora RPM**: the Fedora app is not built on the laptop. On the Mac, `scripts/release-linux.sh` clones HEAD, runs `cargo test --workspace` and `scripts/build-rpm.sh` in the `fedora-builder:45` container (through `fbuild` from the separate buildhost repo, which needs Docker), checks that the RPM installs in a plain Fedora 45 container, then replaces the older RPM in `releases/linux/`. Install it on Fedora with `sudo dnf install ./releases/linux/<rpm>`. The RPM puts `adb` and `scrcpy-server` under `/usr/share/droiddeck/`. Each user adds the Nautilus script once with `install -Dm755 /usr/share/droiddeck/send-to-phone.sh ~/.local/share/nautilus/scripts/"Send to phone (DroidDeck)"`.
- **Mac**: `releases/mac` holds a zipped app; unzip, move it to `/Applications` and open it once, then choose **Open Anyway** under System Settings → Privacy & Security. macOS may ask for USB accessory and local network access; choose Allow.
- **Windows**: nothing to install. The .exe isn't signed, so Windows may show "Windows protected your PC" the first time: choose **More info**, then **Run anyway**. When you pair the phone app, allow DroidDeck on private networks. Closing the window keeps DroidDeck near the clock; quit from there. Some phones need their maker's USB driver before adb sees them.
- **Android**: install the APK from `releases/android` with `adb install -r --user current`. Never uninstall it: that wipes the phone's link key and every pairing.
- There is no update server and no desktop auto-updater.

## About

DroidDeck is a free app by Hardus Bouwer. It has no accounts or cloud, and everything stays on USB or your local network, except what the optional on-phone agent sends to the Claude API while it works.

- **Support my work:** a small gift keeps these apps free. Pay any amount with PayShap (ShapID `0723755590@fnb`), or e-mail for bank details.
- **Get in touch:** [apps@hbit.co.za](mailto:apps@hbit.co.za) · [hbit.co.za](https://hbit.co.za). Questions, ideas or a bug? No sign-up, it goes straight to me.
- **Built with Claude:** designed and directed by Hardus Bouwer; the code was written with Claude Code by Anthropic.
- **More apps:** Free: [Disk Scout](https://github.com/hardbouw/diskscout), [DroidDeck](https://github.com/hardbouw/droiddeck), [Photo Measure](https://github.com/hardbouw/photo-measure), [ImagePrinter](https://github.com/hardbouw/ImagePrinter), [PhotoMark](https://github.com/hardbouw/photomark), [ReaderDeck](https://github.com/hardbouw/readerdeck), [Sonoff Dashboard](https://github.com/hardbouw/sonoff-dashboard), [ScanDeck](https://github.com/hardbouw/scandeck), [CodeDeck](https://github.com/hardbouw/codedeck), [SpeedDeck](https://github.com/hardbouw/speeddeck), [Keyboard Cleaner](https://github.com/hardbouw/keyboard-cleaner), WatchDesk, YoutubeDeck. For businesses: ServiceDeck, Toolify, MailDeck.
- **Need a custom app?** [E-mail me](mailto:apps@hbit.co.za?subject=I%20need%20a%20custom%20app).

## Licence
[MIT](LICENSE). Third-party software it uses or includes keeps its own licences, see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [licenses/](licenses/).

## Author

Hardus Bouwer ([hardbouw](https://github.com/hardbouw)).
