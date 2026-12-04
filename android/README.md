# DroidDeck companion (Android)

A Kotlin app for the phone. It adds live features on top of plain adb:
- a TLS 1.3 link server on port 47100, advertised as `_droiddeck._tcp`, that only accepts paired (certificate-pinned) desktops
- volume (phone notifications, call alerts and now playing were removed on 2026-12-04)
- contacts list and vCard export
- Wi-Fi file access (needs *All files access*)
- clipboard both ways: share sheet and Quick Settings tile (background reading needs adb, through the desktop's clipboard helper)
- app list with names and icons for the desktop app manager
- Wi-Fi screen mirroring without adb (view only)
- "Send to desktop" share target
- "find my phone"
- an on-phone agent (D6): DroidDeck › Agent takes a task, calls the Claude API directly from the phone, and acts through the **Agent control** Accessibility service (off by default; Quick Settings tile to switch it; turn it off before banking)

| Path | What |
| --- | --- |
| `app/src/main/java/za/co/hbit/droiddeck/LinkService.kt` | Foreground service: TLS server, NSD, request dispatch, file ops, contacts, bulk transfers |
| `…/Icons.kt` | App icons as PNGs for the app list |
| `…/Activities.kt` | Setup screen (Compose), pairing, QR scanner (CameraX + ML Kit), share target, clipboard reader, QS tile |
| `…/DroidDeckApp.kt` | App class, find-my-phone |
| `…/SelfUpdate.kt` | Installs a newer APK sent by a paired desktop over the link (core `update_companion`; checks package, signing key and version; Android asks to confirm) |
| `…/ScreenMirror.kt` | Wi-Fi screen mirroring (MediaProjection → H.264), view only |
| `…/agent/AgentService.kt` | Agent control: Accessibility service that reads the screen and taps, swipes and types; the on/off switch logic |
| `…/agent/AgentRunner.kt` | The agent loop: Claude API (`claude-opus-5-5`, low effort) with phone tools; every result carries the new screen |
| `…/agent/AgentActivity.kt`, `AgentTile.kt`, `ApiKeyStore.kt` | Agent screen, the "Agent control" tile, the API key (Keystore-encrypted) |
| `…/agent/ToolifyLink.kt`, `PhotoStore.kt` | Link to Toolify (QR scan, administrator approval, Keystore-encrypted key for Toolify's capture routes only), the `toolify_get` / `toolify_post` / `keep_photo` tools, and the "DroidDeck agent" share target that hands the agent a WhatsApp photo file |
| `…/link/Identity.kt` | Android Keystore EC P-256 identity + pinning TLS contexts |
| `…/link/Store.kt` | Device id, paired desktops, frame I/O |
| `helper/` | The shell-user clipboard helper (dex). See `scripts/build-helper.sh` |

The protocol comes from `../proto/droiddeck.proto`. Package: `za.co.hbit.droiddeck`, so it installs beside Toolify. Release builds are signed with the Toolify keystore through `local.properties` (see `docs/BUILD.md`). Install and update with `adb -P 5038 install -r --user current` only. Needs Android 13 or later (minSdk 33).

**Never uninstall to update.** Uninstalling (or clearing the app's data) deletes the phone's link key from the Android Keystore and the list of paired desktops, so every desktop has to pair again. The version code is the commit count, and the build fails if it can't be found, so a normal build always installs over the old one. A debug and a release build can't replace each other (different keys): stay on release builds.

Pairing codes open only from DroidDeck's own scanner (*Scan desktop QR code*) or from the desktop over USB; the phone's camera app and links on web pages can't open the pairing screen, and a code is refused unless its addresses are local (private ranges, loopback, link-local, Tailscale 100.64.0.0/10 or IPv6 ULA).
