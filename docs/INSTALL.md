# Installing and setting up DroidDeck

For build steps, see [BUILD.md](BUILD.md). This page covers setup on each device.

## Phone (Galaxy S25 Ultra)

1. **Turn on USB debugging.** Open Settings › About phone › Software information and tap *Build number* 7 times. Then turn on Settings › Developer options › USB debugging.
2. **Plug into the Mac or the Fedora desktop.** Accept the *Allow USB debugging?* prompt and tick *Always allow from this computer*. Until you do, DroidDeck shows "Accept the USB debugging prompt on the phone".
3. **USB ⇄ Wi-Fi switching (automatic).** DroidDeck always uses the fastest connection to the phone: USB, then Wi-Fi adb, then the companion link. Each phone appears once in the device list, with "Wi-Fi ready" when a second connection is standing by. While the phone is on USB, DroidDeck turns on adb over Wi-Fi (port 5555) and remembers its Wi-Fi and Tailscale addresses. Unplugging then continues over Wi-Fi within about 10 seconds, and plugging back in moves to USB straight away. On the Mac, open mirror windows follow the switch: Sharp on USB, Fast on Wi-Fi. The Wi-Fi port stays open until the phone restarts; after a restart, plug it in once. You can turn this off under Settings › Wireless adb.
4. **Optional: wireless adb.** In DroidDeck, open the device details › *Wireless adb*. Or on the phone, open Developer options › Wireless debugging › *Pair device with pairing code*, then enter the address and code in DroidDeck › Settings › Wireless adb. DroidDeck reconnects after sleep, using the last address and mDNS.

### Companion app (for Wi-Fi, contacts, mirroring without adb)

1. Install the release build: `scripts/build-apk.sh --install` (`adb -P 5038 install -r --user current`), or drag the APK onto the DroidDeck window (also `--user current`). It needs Android 13 or later and is signed with the Toolify key. Never uninstall it: that wipes the phone's link key and every pairing. A debug build can't replace a release build (or the other way round), so stay on release builds.
2. Open **DroidDeck** on the phone once. This starts the link service.
3. Pair the phone:
   - **Over USB (recommended):** desktop › device details › **Pair companion app**, then tap **Pair** on the phone. (It also takes back "display over other apps" if an older build granted it.) Wi-Fi mirroring and links from the desktop then ask through a notification on the phone.
   - **By QR:** desktop › Settings › *Pair companion app…*, then phone › **Scan desktop QR code**. Use DroidDeck's own scanner: the phone's camera app can't open a pairing code.
   - Check that the certificate code shown on the phone matches the desktop's.
4. Work through the phone's **Setup** list:
   - **All files access**, for browsing files over Wi-Fi.
   - **Contacts**.
   - **Show notifications** (DroidDeck's own: received files, find my phone, mirroring prompts).
   - **Never sleep.** Allow the battery optimisation exemption. Also add DroidDeck under Settings › Battery › Background usage limits › *Never sleeping apps*.
5. **Mirroring without adb** works through the companion: the phone asks **Start recording or casting?** each time; choose **Start**. Tap the DroidDeck notification first if the prompt doesn't appear by itself. All mirroring is view only: DroidDeck has no remote control or "display over other apps". Its only Accessibility service is **Agent control** (step 7), which is off unless you switch it on.
6. Optional: add the **Send clipboard** Quick Settings tile. Phone › Share › **Send to desktop** sends text or files to the desktop. Selected text has **Send to desktop** in its menu (⋮ next to Copy). Files land in `~/Downloads/DroidDeck`.

7. Optional: the **on-phone agent** (D6). Tell it what to do on the phone ("open Settings and turn on Battery Saver") and it does it by itself, on the phone: it calls Anthropic's Claude API directly and taps, swipes and types through its own Accessibility service. Nothing goes through a desktop.
   - Phone › DroidDeck › **Agent**. Paste a Claude API key (console.anthropic.com › API keys); it is stored encrypted on the phone.
   - Turn on **Agent control** with the switch there, or add the **Agent control** Quick Settings tile. **Turn it off before using your banking app**: the banking app only objects while it is on. While it is on, a notification says so and has a **Turn off** button.
   - One tap on the tile switches it on only after this one-time grant over adb; without it, the tile opens DroidDeck's switch in Android's accessibility settings:
     `adb -P 5038 shell pm grant za.co.hbit.droiddeck android.permission.WRITE_SECURE_SETTINGS`
   - While the agent works, the screen's text (and screenshots when it needs one) go to the Claude API. It asks before sending, posting, buying, paying, deleting or calling, and never types into password fields. **Stop** on the Agent screen, or **Turn off** in the notification, stops it at once.
   - **Toolify (optional):** in Toolify, Agent Pending Verification › Agent phones (administrators) › **Show link QR code**; on the phone, Agent › ⋮ › **Link Toolify** and scan it; approve the phone in Toolify. The agent can then capture notes, fuel slips and diesel sheets you point it at into Toolify's Pending Verification pages, with the original photos (WhatsApp's Share › **DroidDeck agent**, or a screenshot for HD photos). Its Toolify key works only for capturing; a person approves everything in Toolify. See Toolify's `docs/agent-phone.md`.

**How clipboard sync works.** Text only. Desktop → phone works over adb or the DroidDeck app. Phone → desktop in the background needs adb (USB, or Wi-Fi/Tailscale adb, which DroidDeck turns on while the phone is plugged in): Android only lets an app read the clipboard while it's in front, so DroidDeck runs a small helper over adb. The device card shows whether the clipboard is syncing. After a phone restart, plug it in once. Over the DroidDeck app only, **Pull** puts a notification on the phone; tap it to send. A locked phone sends nothing.

The link uses TLS 1.3, with both certificates pinned at pairing. Over USB it goes through `adb forward`; on Wi-Fi the desktop finds the phone with mDNS (`_droiddeck._tcp`). Nothing leaves your network, except what the optional agent sends to the Claude API while it works.

## Mac (MacBook Air M5)

1. Build (see BUILD.md) and copy `DroidDeck.app` to `/Applications`. Open it. The icon appears in the menu bar and the main window opens.
2. If macOS asks whether DroidDeck may access **USB accessories** or the **local network**, choose **Allow**.
3. Allow notifications when asked. DroidDeck only uses them for its own messages (a file arrived from the phone, errors). Phone notifications, call alerts and now playing were removed on 2026-12-04.
4. Finder: menu bar › **Open phone in file manager** mounts the phone under Finder › Locations (WebDAV). Drag files both ways, or open a file and save it back. You can also drag files and folders straight out of DroidDeck's Files list onto Finder or the desktop; each is copied from the phone when you drop it.
5. Clipboard: copying text on either side syncs automatically (Settings › *Sync clipboard automatically*). Passwords from password managers and files copied in Finder are not sent. Settings › *Start DroidDeck at login* keeps it running. Hotkeys: ⌃⌥⌘C pushes the Mac clipboard to the phone, ⌃⌥⌘V pulls the phone's, ⌃⌥⌘S sends a file.
6. Send to phone from Finder: right-click a file › Services › **Send to Phone (DroidDeck)**, or › Open With › DroidDeck. APKs are installed; other files go to the phone's `Download/DroidDeck`.
7. **Mirroring speed** (view only): mirror windows have a Fast / Balanced / Sharp picker. Wi-Fi and Tailscale connections start on Fast (1024 px, 2.5 Mbit/s, 30 fps); USB starts on Sharp (1920 px, 10 Mbit/s, 60 fps). Over a Tailscale relay (`tailscale ping` shows "via" a public address instead of "direct") every frame takes a round trip through the relay, so expect a delay. Being on the same Wi-Fi as the phone, or using USB, is much faster.
8. **Photos gallery:** double-click a photo in the Photos tab to open it full size. Move with ← → (or the arrows or a swipe); videos play in place; Esc closes. Originals are copied from the phone on demand and cached, up to 2 GB.
9. **Webcam:** the *Webcam* page opens the phone's front or back camera in a window (adb, Android 12+). In that window, ⟳ rotates the view, 📷 saves a photo to `~/Pictures/DroidDeck`, and Record saves a video to `~/Movies/DroidDeck` (no re-encoding; the rotation is stored in the file). macOS only accepts new system cameras from apps signed with a paid Apple developer account. To use the phone camera in Zoom, Meet or FaceTime anyway, capture that window in OBS Studio and use *Start Virtual Camera*.
10. **Speed Test:** pick a connection (USB, Wi-Fi adb or Tailscale, or the companion link) and a test size, add a label such as the cable or network name, and run it. DroidDeck uploads and then downloads random data and measures latency. Each run is saved with what it ran over: the USB link speed (e.g. "USB 5 Gb/s", or "480 Mb/s" for a USB 2 cable) or the phone's Wi-Fi network, band and link rate. The history lets you compare cables and networks.
11. Data (SQLite history, pairings, TLS identity) lives in `~/Library/Application Support/DroidDeck/`. Settings › *Export diagnostics…* writes a report to attach when something goes wrong.

## Fedora desktop (GNOME on Wayland)

1. Install the RPM built on the Mac: in the repo, `git pull`, then `sudo dnf install ./releases/linux/<rpm>` (BUILD.md › Fedora RPM). Or build and install with `linux/install.sh`. `droiddeck --version` and About show the version with the RPM release. Start **DroidDeck** from Activities. With the RPM, add the Nautilus script once: `install -Dm755 /usr/share/droiddeck/send-to-phone.sh ~/.local/share/nautilus/scripts/"Send to phone (DroidDeck)"`.
2. **Files:** header bar › *Open phone in file manager* mounts the phone as a normal folder at `~/DroidDeck/<phone name>` (FUSE, needs `sudo dnf install fuse3`) and adds it to the Nautilus sidebar. Every app can open and save files there. If FUSE isn't available, DroidDeck falls back to a GVfs WebDAV mount. You can also drag files out of DroidDeck's Files list into Nautilus. A Nautilus script adds right-click › Scripts › *Send to phone (DroidDeck)*.
3. **Clipboard:** GNOME on Wayland only lets the focused app use the clipboard. For background sync, turn on the **DroidDeck clipboard** GNOME extension (installed with the RPM): DroidDeck › Settings › *Background clipboard sync* › **Turn on**, or `gnome-extensions enable droiddeck-clipboard@hbit.co.za`. GNOME may only see a newly installed extension after you log out and back in once. Without it the clipboard syncs when the DroidDeck window gets focus. Settings › *Start DroidDeck at login* keeps it running in the background. For hotkeys, add GNOME custom shortcuts:
   - `droiddeck --push-clipboard`, for example on Ctrl+Alt+C
   - `droiddeck --pull-clipboard`, for example on Ctrl+Alt+V
4. **Mirroring** needs `gstreamer1-plugin-gtk4`, `gstreamer1-plugins-bad-free` (h264parse) and `gstreamer1-plugin-libav` (or openh264). Mirroring is view only. Mirror windows have a Fast / Balanced / Sharp picker; Wi-Fi starts on Fast, USB on Balanced.
5. **Phone as webcam** (Webcam page): the phone's camera appears to video apps (Meet, Zoom, OBS) as a camera. It needs adb (USB or wireless debugging), Android 12 or newer, and the v4l2loopback module. One-time setup:
   ```bash
   sudo dnf install v4l2loopback
   echo 'options v4l2loopback video_nr=10 card_label="DroidDeck" exclusive_caps=1' | sudo tee /etc/modprobe.d/droiddeck.conf
   echo v4l2loopback | sudo tee /etc/modules-load.d/droiddeck.conf
   sudo modprobe v4l2loopback
   ```
   Then pick the DroidDeck camera device and the front or back camera, and click **Start webcam**. Rotate turns both the preview and what video apps see. The camera and Record buttons save photos to `~/Pictures/DroidDeck` and MP4 videos to `~/Videos/DroidDeck`. Without a loopback device the page still previews, takes photos and records. Double-click a photo in the Photos tab for a full-size gallery. Sound still comes from the computer's microphone. The webcam isn't available on the Mac: it would need a camera extension that the free Apple ID can't sign.
6. **MTP devices** (Kindle, GoPro, Garmin, Quest) need `libmtp`. Use Settings › *Scan USB for MTP devices*. Android phones should stay in USB debugging mode, because ADB and MTP can't share the USB connection.
7. **Speed Test** works as on the Mac. The USB link speed comes from `/sys/bus/usb`.
8. Closing the window keeps DroidDeck running for clipboard sync and transfers. Quit from the ☰ menu (Ctrl+Q).

## Language

Both desktop apps and the phone app come in English and Afrikaans:
- **Mac and Fedora:** Settings › Language, then restart the app.
- **Phone:** follows the phone's language.
