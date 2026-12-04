# DroidDeck — Plan

Snapshot of the Claude doc "DroidDeck – Combined Android ↔ Mac App Plan" (17 Nov 2026). The doc is the live version; update this file when it changes.

## Summary

DroidDeck is one desktop app (Mac and Fedora) plus a later Android companion. It combines MacDroid's file-manager access with LinkMyMac's phone features.

- **File mode:** works with no app on the phone, through ADB or MTP.
- **Link mode:** adds the companion app for live features such as Wi-Fi files, contacts and mirroring without adb (phone notifications and messages were removed on 2026-12-04).

**Scope:** personal use only, on Hardus's MacBook Air M5, Fedora desktop (GNOME on Wayland) and Galaxy S25 Ultra. Everything is built locally. The APK is signed with the Toolify key and installed with adb. There are no app stores, accounts, cloud services or update servers.

## Initial build: main features

The first usable build runs on both Mac and Fedora over ADB only; it needs no companion app yet.

| # | Feature | What the initial build does (Mac and Fedora) |
| --- | --- | --- |
| 1 | Device connection | USB ADB and wireless ADB (QR pairing); device list with name, model, Android version and battery; auto-reconnect; a hint when the phone hasn't authorised USB debugging yet |
| 2 | File management | Phone in the Finder sidebar on Mac and in Nautilus on Fedora; internal storage and SD card; copy both ways with drag and drop; edit in place; create, rename, duplicate and delete; sort (natural name order, size, date, type), filter the folder, search the whole phone, hidden files, multi-select; transfer queue and activity log with speed, time left, cancel and retry (Retry continues where it stopped; jobs follow the phone from USB to Wi-Fi); asks Replace, Skip or Keep both when names clash; copies keep their dates |
| 3 | Clipboard management | Two-way text sync; image clipboard from phone to desktop; clipboard history with search, pin and re-send; push/pull hotkeys. It runs through a small scrcpy-style helper pushed over ADB, so Android's background clipboard block doesn't apply |
| 4 | Photos quick import | DCIM and Screenshots thumbnail browser; bulk import to a chosen folder, never deleting from the phone |
| 5 | Quick actions | In the Mac menu bar and the Fedora window header: battery level, "Send file to phone", clipboard push/pull, open the phone in the file manager |
| 6 | APK install | Drag an APK onto the window to install or update it (`adb install -r`) |

Later phases add mirroring, contacts, folder sync and MTP devices (notifications, message replies and call alerts were built, then removed on 2026-12-04). The webcam feature is parked.

## Full feature set (all phases)

**Devices and connection**
- USB (ADB or MTP), wireless ADB and companion pairing by QR code.
- Bonjour/Avahi discovery and auto-reconnect.
- Several devices at once.
- A diagnostics screen with an exportable report.

**Files (from MacDroid)**
- File-manager mount, both-way copy and edit in place.
- Folder operations, plus a transfer queue and log.
- MTP devices (Kindle, GoPro, Garmin, Quest).

**Phone on the desktop (from LinkMyMac)**
- ~~Notifications with per-app filters and optional history.~~ Removed 2026-12-04 (Hardus: "just bothering me").
- ~~Replies from notifications.~~ Removed 2026-12-04.
- Clipboard sync and history.
- Photos browser and contacts viewer/export.
- Screen mirroring, view only (remote control removed 2026-12-04; D4).
- On-phone agent (D6, 2026-12-04): DroidDeck › Agent runs a Claude agent on the phone itself, which acts through the **Agent control** Accessibility service. Off by default; one-tap tile to switch it off before banking.

**New in DroidDeck**
- ~~Call alerts with answer, decline or silence.~~ Removed 2026-12-04.
- App manager: install, uninstall, list and back up APKs.
- Battery and volume controls (now playing removed 2026-12-04).
- Folder sync and auto-import, with a review step before deletes.
- "Send to phone" from the share sheet or file manager.
- English and Afrikaans UI.

## Architecture

All phone logic lives in one Rust core. The Mac UI is SwiftUI calling the core through UniFFI; the Fedora UI is GTK4 + libadwaita calling it directly. Only the thin UI and file-manager layers differ per OS. Without the companion, the core works through ADB/MTP. With it, the core talks to the companion over a TLS link, which is tunnelled over `adb forward` on USB.

| Part | Choice | Why |
| --- | --- | --- |
| Shared core | Rust library `droiddeck-core`: device tracking, adb control, transfers, clipboard helper, link protocol | One implementation for both OSes; easy to unit-test |
| Mac UI | SwiftUI menu-bar app, core via UniFFI; targets the macOS on the M5 | Native look; only one Mac to support |
| Fedora UI | GTK4 + libadwaita (gtk-rs), core linked directly | Native GNOME look |
| Mac file browsing | File Provider extension if the free Apple ID team allows it (Phase 0 spike); fallback is a local WebDAV server mounted in Finder | Phone in Finder either way |
| Fedora file browsing | FUSE mount (fuser crate), shown in Nautilus | Built into Linux |
| USB / wireless ADB | Bundled platform-tools `adb` per OS, on private server port 5038 | Doesn't conflict with a system adb |
| Clipboard | Helper pushed over ADB that runs as the shell user (scrcpy-style) | Avoids Android's background clipboard block |
| MTP | libmtp (LGPL 2.1, dynamic) | Non-ADB devices |
| Mirroring (view only) | scrcpy-server over ADB with control=false; VideoToolbox on Mac, GStreamer/FFmpeg on Fedora | Low latency; no Accessibility permission needed |
| Webcam | Parked: the Mac camera extension needs a paid Apple account | Free Apple ID chosen |
| Link protocol | Protobuf over TLS 1.3, certificate pinned at QR pairing; a control stream plus bulk streams | Private; big transfers don't block the control stream |
| Discovery | Bonjour (Mac), Avahi (Fedora), NSD (Android) | No IP addresses to type |
| Companion | Kotlin foreground service (no NotificationListenerService or AccessibilityService since 2026-12), MediaStore and Contacts providers | Fewest restricted permissions |
| Local data | SQLite per desktop: pairings, clipboard history, transfer log | Stays on the device |

## Roadmap

Each phase ends at a gate tested by hand on the S25 Ultra, the M5 and the Fedora desktop. The estimates assume full-time work starting Mon 23 Nov 2026, with no holiday break.

| Phase | Contents | Gate | Estimate | Ends around |
| --- | --- | --- | --- | --- |
| 0 Foundations | New repo, Rust core, Mac and Fedora app shells, bundled adb, USB device list | S25 Ultra shows with name and battery on both desktops | 1 week | Fri 27 Nov 2026 |
| 1 Initial build: files and clipboard | File-manager mount, copy both ways, edit in place, clipboard sync and history, photo import, APK install | Edit a phone file in a desktop app and save it back; copy on desktop, paste on phone | 3 weeks | Fri 18 Dec 2026 |
| 2 Companion and Wi-Fi | Android app, QR pairing, TLS link, discovery, Wi-Fi files, notifications (later removed), photos, MTP devices | Unplug USB; clipboard still arrives | 3 weeks | Fri 8 Jan 2027 |
| 3 Screen | Mirroring on Mac and Fedora (remote control later removed, D4) | See the phone from both desktops | 2 weeks | Fri 22 Jan 2027 |
| 4 Beyond both apps | Message replies and call alerts (both later removed), contacts, app manager, battery/volume, folder sync, Send to phone | A full working day with no manual reconnect | 3 weeks | Fri 12 Feb 2027 |
| 5 Polish | Afrikaans, diagnostics export, signed-APK build script, install notes for both desktops | — | 1 week | Fri 19 Feb 2027 |

## Risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Free Apple ID team may not allow a File Provider extension | No native Finder sidebar entry | Phase 0 spike; WebDAV fallback |
| Free Apple ID can't sign the Mac camera system extension | No webcam on Mac | Webcam parked |
| GNOME on Wayland can't watch the clipboard in the background | Desktop-to-phone clipboard on Fedora isn't fully automatic | Sync on window focus plus hotkeys bound as GNOME custom shortcuts; phone-to-desktop works via the ADB helper |
| Android 13+ "restricted settings" blocks sideloaded apps from getting Accessibility and notification access | Companion features can't be switched on at first | No longer applies: the companion has used neither since 2026-12-04 |
| Samsung battery optimisation kills background services | The link drops | Foreground service, a "never sleeping apps" setup step, reconnect on wake |
| ADB and MTP can't share the USB interface | Mode confusion | One USB mode per device, with a clear switch |
| File-manager mounts are fiddly on both OSes | Stale or slow view | Read-through cache, explicit refresh, conflict copies |
| Two desktop UIs double the UI work | Slower phases | All logic in the Rust core; thin UIs |
| Call audio can't route to the desktop | Calls are alert and control only | Scope it that way (call alerts removed 2026-12-04) |
| Reusing the Toolify key | A leak affects both apps | Offline backup; never in a repo; check `~/Documents` isn't synced to iCloud, since the `.jks.base64` copy is just as sensitive |

## Distribution and signing

| Part | How |
| --- | --- |
| Android signing | Release build signed with the Toolify keystore at `~/Documents/AndroidKeys/toolify-release.jks`; Gradle reads the path from `TOOLIFY_ANDROID_KEYSTORE_FILE` in the git-ignored `android/local.properties` (same as Toolify) |
| Android package | Its own applicationId (e.g. `za.co.hbit.droiddeck`), so it installs beside Toolify |
| Android install and updates | `adb install -r --user current` only (never uninstall: that wipes the phone's key and every pairing). The phone app can also install a newer APK a paired desktop sends over the link (`SelfUpdate.kt`, core `update_companion`); no server, no auto-updates |
| Mac app | Built in Xcode on the M5, signed with the free Apple ID personal team |
| Fedora app | RPM built on the Mac by `scripts/release-linux.sh` (`fedora-builder:45` container) and committed to `releases/linux/`; on the laptop `git pull`, then `sudo dnf install ./releases/linux/<rpm>` |

## Decisions

| Question | Decision |
| --- | --- |
| Who uses it | Hardus only: MacBook Air M5, Fedora desktop, S25 Ultra |
| Name | DroidDeck |
| Distribution | No app stores, no update server, no desktop auto-updates |
| Mac signing | Free Apple ID personal team |
| Android signing | Toolify keystore at `~/Documents/AndroidKeys/toolify-release.jks`, via `TOOLIFY_ANDROID_KEYSTORE_FILE` in `android/local.properties` |
| Android updates | `adb install -r --user current` only |
| Minimum OS | Whatever the M5 and S25 Ultra run now; the phone app needs Android 13+ (minSdk 33) |
| Linux | Fedora (GNOME on Wayland) in the initial build |
| Repo | Private `hardbouw/droiddeck`, local folder `~/Documents/Coding Projects/DroidDeck`, commit directly to main |
| Time | Full time |

## Sources

- [MacDroid](https://www.macdroid.app/)
- [MacDroid on the Mac App Store](https://apps.apple.com/us/app/id1476545828)
- [LinkMyMac (formerly LinkMyDroid) on the App Store](https://apps.apple.com/KW/app/id6755784154)
- [LinkMyDroid on AlternativeTo](https://alternativeto.net/software/linkmydroid/about)
