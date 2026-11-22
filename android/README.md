# DroidDeck companion (Android)

A Kotlin app for the phone. It adds live features on top of plain adb:
- a TLS 1.3 link server on port 47100, advertised as `_droiddeck._tcp`, that only accepts paired (certificate-pinned) desktops
- notification mirroring with replies, actions and dismiss, plus call alerts (answer, decline, silence)
- now playing and media controls, volume
- contacts list and vCard export
- Wi-Fi file access (needs *All files access*)
- clipboard both ways: share sheet and Quick Settings tile (background reading needs adb, through the desktop's clipboard helper)
- app list with names and icons for the desktop app manager
- Wi-Fi screen mirroring and remote control without adb
- "Send to desktop" share target
- "find my phone"

| Path | What |
| --- | --- |
| `app/src/main/java/za/co/hbit/droiddeck/LinkService.kt` | Foreground service: TLS server, NSD, request dispatch, file ops, contacts, bulk transfers |
| `…/NotificationService.kt` | NotificationListenerService: notifications, calls, media sessions |
| `…/Activities.kt` | Setup screen (Compose), pairing, QR scanner (CameraX + ML Kit), share target, clipboard reader, QS tile |
| `…/DroidDeckApp.kt` | App class, find-my-phone |
| `…/RemoteControl.kt` | Accessibility service (remote taps, typing, buttons) and Wi-Fi screen mirroring (MediaProjection → H.264) |
| `…/link/Identity.kt` | Android Keystore EC P-256 identity + pinning TLS contexts |
| `…/link/Store.kt` | Device id, paired desktops, frame I/O |
| `helper/` | The shell-user clipboard helper (dex). See `scripts/build-helper.sh` |

The protocol comes from `../proto/droiddeck.proto`. Package: `za.co.hbit.droiddeck`, so it installs beside Toolify. Release builds are signed with the Toolify keystore through `local.properties` (see `docs/BUILD.md`). Install and update with `adb -P 5038 install -r --user current` only.
