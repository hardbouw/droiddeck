# DroidDeck full audit and fix plan — 2026-11-22

Audit only: no code was changed. This file is both the audit record and the plan to hand to the
agent that does the fixes. Start at [Part 3](#part-3--fix-plan) if you are that agent, and read
[Part 4](#part-4--rules-for-the-agent-doing-the-fixes) before your first commit.

- **Asked by:** Hardus, after two problems on 21 Nov: the Mac could not pull the phone's
  clipboard (the phone's "Send clipboard" worked), and the pairing with the MacBook was stale
  and had to be removed and added again.
- **Scope:** Rust core, Mac app, Android companion and helper, Fedora app, build and release
  scripts, packaging, docs. Tree at `39cbd4c` plus another session's uncommitted edits to
  `Activities.kt`, `core/src/apps.rs` and `scripts/build-apk.sh` (left untouched).
- **Method:** every source file was read in full by Claude (Fable 5.2) or one of four
  sub-reviewers (core, Mac, Android, Fedora + scripts). The findings marked High, and both
  reported problems, were re-checked against the source by the lead reviewer.
- **What was run:** `cargo test -p droiddeck-core --locked` (66 tests pass) and
  `cargo clippy -p droiddeck-core --all-targets` (7 minor warnings, no errors). The Mac app's
  data folder and database were read (names, dates, ids, counts; no clipboard or notification
  text).
- **What was not run:** no app was built or driven, nothing was tested on the phone or on
  Fedora, and the phone was not on adb during the audit. Findings that depend on Android,
  macOS or GNOME runtime behaviour are marked **NV** (needs verification) and say what to check.

## Summary

| Area | High | Medium | Low | 
| --- | --- | --- | --- |
| Link, pairing, clipboard (L) | 2 | 6 | 7 |
| Core: files, sync, mounts, adb (C) | 3 | 13 | 11 |
| Mac app (M) | 2 | 20 | 8 |
| Android app (A) | 1 | 11 | 11 |
| Fedora app (F) | 1 | 9 | 15 |
| Build, release, docs (B) | 0 | 4 | 8 |

The ten that matter most:

1. **L1** Pull clipboard only works over adb. Over the Wi-Fi link it cannot work at all.
2. **L2** When the phone app's identity is reset (reinstall, clear data, clone), nothing on
   either side says so. The pairing just looks dead.
3. **C1** A WebDAV or FUSE move/copy onto a storage root, onto itself or onto a parent runs
   `rm -rf` on the destination first. It can wipe phone storage.
4. **C2** Uploads overwrite the phone file in place. A dropped or cancelled upload leaves a
   truncated file or none.
5. **C3** A failed phone read is served to Finder as a complete, truncated download.
6. **A2** Any web page or app can open the phone's pairing dialog with an attacker's certificate.
7. **C6** Plugging in USB silently opens adb on TCP 5555 on the phone, on every network, by default.
8. **M4** After every clip received from the phone, the Mac drops the next thing you copy.
9. **A3** `build-apk.sh --install` still installs for every Android user, recreating the Dual
   Messenger clone that fights the real app for port 47100.
10. **B3** Every release binary is committed. The repo already holds 55 MB of history after
    three days and grows about 10 MB per Fedora change.

---

## Part 1 — The two reported problems

### P1. The Mac could not pull the phone clipboard; "Send" on the phone worked

**Cause (confirmed in code):** pull exists only through the adb helper. There is no pull over
the companion link.

- `core/src/ffi.rs:1262-1267` `pull_clipboard` calls `clip.request_current(&serial)` and nothing
  else. `core/src/clipboard.rs:160-168` writes `GET` to the helper process that runs over adb.
- Push has a link fallback (`ffi.rs:731-739` `push_clip_to`). Pull has none.
- `proto/droiddeck.proto` has no clipboard-request message. `ClipboardUpdate` (line 81) is a
  one-way push, and the phone treats every one it receives as "set my clipboard"
  (`LinkService.kt:263`).
- The phone's "Send clipboard" button opens the invisible `ClipboardActivity`
  (`Activities.kt:420-448`), which reads the clipboard while it has focus and pushes it over
  the link. That works on Wi-Fi with no adb.

**Evidence it was this:** during the audit the phone was connected by link only (no device on
`adb -P 5038 devices`), and the Mac's pairing row has an empty `adb_serial`. In that state
every pull fails with an adb "device not found" style error for the serial `link:ph-…`.

**Why you saw no useful message:** the error is only a 4-second toast inside the main window
(M1). From the hotkey or the menu bar with the window closed, nothing shows.

**Three more ways a pull can silently do nothing, even on USB:**

- The phone's clip equals the newest phone entry in history: the database dedupe returns
  nothing and the Mac is never told (L3).
- "Sync clipboard automatically" is off: the pulled clip goes to history only, not to the Mac
  pasteboard (M3).
- The phone is locked or the clipboard is empty: the helper prints nothing at all (L4, NV).

**Fix:** work package [WP1](#wp1--clipboard-pull-over-the-link-and-clipboard-reliability).

### P2. The pairing with the MacBook went stale

**Most likely cause (inferred from the Mac's data, not seen on the phone):** the phone app's
data was reset on 21 Nov, which gave the phone a new device id and a new certificate. The Mac
kept pinning the old certificate, so every connection failed.

Evidence:

- The Mac's identity files (`~/Library/Application Support/DroidDeck/identity/`) are dated
  17 Nov 17:54 and unchanged. The Mac did not regenerate anything.
- The Mac's database and its write-ahead log contain **three** phone device ids:
  `ph-783a64cab486` (in use on 18 Nov), `ph-f4e0d14c99f3`, and the current `ph-70f3354ec7d7`
  (paired 21 Nov 21:50:01). The id lives in the phone app's SharedPreferences
  (`Store.kt:18-21`) next to the list of trusted desktops, and is only created when missing.
  A new id means a new app data set: an uninstall and reinstall, "Clear data", or a second
  copy of the app (the Dual Messenger clone in Android user 95).
- Notifications stopped arriving at 17:36 on 21 Nov; the Android commit `39cbd4c` is at 17:59;
  the re-pair is at 21:50.
- An uninstall also deletes the Android Keystore key, so the phone's certificate changes.

**Other causes the code allows, in order of likelihood:**

1. **Dual Messenger clone holds port 47100 (A3).** The clone has its own key and an empty
   desktop list. Ports are shared by all Android users, so whichever copy starts first owns
   the link port. The memory note from 18 Nov records this exact failure.
2. **Phone key regenerated without a reinstall (A1, NV).** `Identity.ensure()` generates a new
   key whenever `containsAlias` returns false, which Android also does on a Keystore error.
3. **Wi-Fi address lost (L5).** After pairing over USB the Mac stores no Wi-Fi address for the
   phone and depends on mDNS alone. Re-pairing over Wi-Fi stores the address, so it looks like
   a pairing fix.
4. **Phone service was dead**, and opening the app to re-pair restarted it (A6, A9).

**Why it looked stale instead of telling you what was wrong:**

- The phone only writes `connection ended: … is not paired` to logcat (`LinkService.kt:190-193`).
  No screen or notification shows a rejected desktop.
- The Mac shows the link error only in Settings › Companion link, loaded when that screen
  opens (M5). The core keeps logs in memory only (L10), so there is nothing to read afterwards.
- Neither side notices that the same physical phone now has a different app identity.

**How to tell next time, before re-pairing:** Mac Settings › Companion link shows the last
error. "certificate XX is not paired" means the phone's certificate changed (reinstall or
clone). "phone not found on USB or the network" means an address or service problem. On the
phone, About shows the phone certificate; compare it with the fingerprint in the Mac's list.

**Fix:** work package [WP2](#wp2--pairing-resilience-and-diagnostics). Until then: never
uninstall the phone app (use `adb install -r --user current`), and remove a clone with
`adb -P 5038 shell pm uninstall --user 95 za.co.hbit.droiddeck`.

---

## Part 2 — Findings

Severity: **High** = data loss, a security hole reachable without a paired device, or a main
feature that cannot work. **Medium** = a real bug or weakness with a narrower trigger.
**Low** = small, cosmetic or defence in depth. **NV** = needs verification on a device.
All findings are **open**. Paths are relative to the repo root; Android Kotlin files are under
`android/app/src/main/java/za/co/hbit/droiddeck/`.

### L — Link, pairing and clipboard

**L1 · High · Pull clipboard has no link path** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:1262-1267`; `core/src/clipboard.rs:160-168`; `proto/droiddeck.proto:81`; `LinkService.kt:263`.
- Problem: see P1. Pull fails for every link-only device, and both desktop apps still offer it.
- Fix: add a `ClipboardRequest` message; the phone answers by starting `ClipboardActivity`
  (it already supports a `toast=false` extra, `Activities.kt:443`); the core uses adb when
  `adb_ready(serial)` and the link otherwise. Details in WP1.

**L2 · High · A reset phone identity is invisible on both sides**
- **Partly fixed** (2026-12-04): the core spots a paired phone whose app comes back with another id ("reinstalled … Pair again", kept over the pin error it causes) and `LinkStatus.error_kind` classifies errors. Device-card display and Pair again on the desktops: see the Mac/Fedora rows.
- Where: `LinkService.kt:190-193`; `core/src/link/manager.rs:236-243`; `mac/DroidDeck/Views/SettingsView.swift:48`.
- Problem: see P2. A pin mismatch is retried for ever with 30 s backoff and shown nowhere the
  user looks.
- Fix: classify the link error (pin mismatch, unreachable, refused), publish it to the device
  card on Mac and Fedora with a "Pair again" action, and show rejected desktops on the phone.
  When an adb device reports a `device-id` that differs from the pairing stored for that adb
  serial, say "DroidDeck on this phone was reinstalled; pair again". Details in WP2.

**L3 · Medium · A manual pull or send can be dropped by three echo guards** — **Fixed** (2026-12-04)
- Where: `core/src/db.rs:199-203` (`return Ok(None)`); `core/src/ffi.rs:527` and `:532-534`; `DroidDeckApp.kt:59`.
- Problem: `add_clip` skips text equal to the newest row from the same side, so
  `clipboard_received` never fires. The phone's `sendClipboardText` returns true ("Sent")
  without sending when the text equals the last clip the desktop pushed. The guards exist to
  stop automatic echo, but they also swallow explicit user actions.
- Fix: pass a `manual` flag through pull and through the phone's Send. For manual actions skip
  the guards and, when the row already exists, re-emit that row instead of inserting.

**L4 · Medium · The helper answers a forced GET with silence (NV)** — **Fixed** (2026-12-04)
- Where: `android/helper/src/za/co/hbit/droiddeck/helper/Main.java:127`, `:139`; `core/src/clipboard.rs:123`.
- Problem: a null or empty clip, or a non-text clip, returns without printing. Android returns
  a null clip to the shell user while the phone is locked (NV). `ERR` lines are only logged.
  `pull_clipboard` has already returned `Ok` when `GET` was written, so the user gets neither
  a clip nor an error.
- Fix: for a forced GET print `ERR empty` or `ERR locked`. Make pull wait up to 3 s for
  `TEXT`, `IMG` or `ERR` and return the error.

**L5 · Medium · Pairing over USB stores no Wi-Fi address; known addresses are not used**
- Where: `core/src/link/pairing.rs:215` and `:222`; `core/src/link/manager.rs:266-277`; `core/src/ffi.rs:474`.
- Problem: when the phone pairs through the adb reverse tunnel the peer is loopback, so
  `last_host` is empty and the Wi-Fi link depends on mDNS alone. The addresses the core
  already records under `wifi_addrs.<serial>` (LAN and Tailscale) are never tried for the
  link. Re-pairing also resets `adb_serial` to empty.
- Fix: have the phone send its IPv4 addresses in `PairRequest` and `Hello`; add the stored
  `wifi_addrs` for the pairing's adb serial as link candidates; keep `adb_serial` when a
  pairing is replaced.

**L6 · Medium · Reconnect after wake does not test connections that look alive**
- **Partly fixed** (2026-12-04): `kick()`/`reconnect()` pings every live link and closes it after 3 s without a pong. Network-change hooks: see the Mac/Fedora rows.
- Where: `core/src/link/manager.rs:136-141`; `core/src/link/mod.rs:227-236`; `mac/DroidDeck/AppModel.swift:124`.
- Problem: `kick()` only resets backoff on empty slots. A dead socket is noticed by the 35 s
  receive timeout or a failed ping write. Until then sends are queued and reported as sent,
  and requests time out. There is no network-change hook on either desktop (NV for how long
  this lasts after a real sleep).
- Fix: on `reconnect()` send a ping on each live connection and close it if no pong arrives in
  3 s. Call `reconnect()` from an `NWPathMonitor` change on the Mac and a `gio::NetworkMonitor`
  change on Fedora.

**L7 · Medium · An old connection's close handler clears the slot of its replacement**
- **Fixed** (2026-12-04): a closing connection clears the slot only when the slot has no live connection, and only then emits Disconnected.
- Where: `core/src/link/manager.rs:288-298` with `:199-203`.
- Problem: when the route changes (cable plugged in) the old connection is closed and a new one
  opened. The old I/O thread's `on_closed` sets `s.conn = None` for the device without checking
  which connection it belongs to. If it runs after the new connection is stored, the new one is
  orphaned (still alive, still pinging) and a third is opened. A false Disconnected event is
  also emitted.
- Fix: give each connection an id and clear the slot only when the ids match.

**L8 · Medium · The link manager works serially and polls adb for ever**
- **Partly fixed** (2026-12-04): a phone without the companion id is asked once a minute, not every 2 s. Connecting per device on its own thread is not done.
- Where: `core/src/link/manager.rs:147-166`, `:191-246`.
- Problem: one tick connects to each pairing in turn, each candidate with a 5 s connect plus
  handshake plus Hello timeout, so one unreachable phone delays every other. For any adb device
  without the companion's `device-id` file, `refresh_serial_map` runs `adb shell cat …` every
  2 seconds for as long as it is plugged in.
- Fix: connect per device on its own thread; cache a negative result for 60 s.

**L9 · Low · The desktop identity is regenerated on any read error**
- **Fixed** (2026-12-04): a new identity only when both files are missing (otherwise an error); files written 0600 through a temp file and rename.
- Where: `core/src/link/tls.rs:57-68`.
- Problem: if either file fails to read for any reason, a new identity is written over both.
  Every phone pairing then goes stale. The key is written with default permissions and
  chmodded afterwards, with the chmod result ignored. It did not happen on this Mac.
- Fix: regenerate only when both files are absent; otherwise return an error. Create the key
  with mode 0600 and write through a temp file plus rename.

**L10 · Low · No log survives a restart**
- **Fixed** (2026-12-04): log also goes to `droiddeck.log` (0600, 2 MB plus `.log.1`); diagnostics include its last 800 lines.
- Where: `core/src/ffi.rs:216-223`.
- Problem: logs live in a ring buffer in memory. Yesterday's failures left no trace.
- Fix: also append to `<data dir>/droiddeck.log`, capped at about 2 MB with one rotated copy.
  Include it in the diagnostics export.

**L11 · Low · Pairing server details**
- **Fixed** (2026-12-04): each pairing attempt on its own thread (at most 8, 5 s timeouts); `pair-qr.png` deleted on pairing, on stop and at start.
- Where: `core/src/link/pairing.rs:136`, `:160-178`, `:200`; `core/src/ffi.rs:1577`.
- Problem: one accept loop handles one connection at a time with a 15 s read timeout, so any
  LAN host can stall pairing by connecting and staying silent. `pair-qr.png`, which holds the
  one-time token, stays in the data folder (mode 0644) after pairing.
- Fix: handle each accepted socket on its own thread with a 5 s handshake limit; delete the
  PNG in `stop_pairing` and when pairing completes.

**L12 · Low · 64 MiB frames are allocated up front on both sides**
- **Fixed** (2026-12-04, desktop side): frames grow with the data that arrives instead of allocating the claimed length. The 64 MiB limit stays because contact exports with photos can be large.
- Where: `core/src/link/mod.rs:31`, `:54`; `link/Store.kt:53`, `:58`.
- Fix: 8 MiB for control frames (images up to 8 MB still fit).

**L13 · Low · The protocol version is sent but never checked** — **Fixed** (2026-12-04)
- Where: `core/src/link/mod.rs:26`; `LinkService.kt:53`, `:229`.
- Problem: adding messages (WP1) will meet old phone builds that ignore them. The desktop then
  waits for a timeout with no hint that the phone app is old.
- Fix: bump to 2 with WP1; when `hello.protocol` is lower than a feature needs, return
  "Update DroidDeck on the phone".

**L14 · Low · Unpair is one-sided**
- Where: `core/src/ffi.rs:1614-1619`; `Activities.kt:205`.
- Problem: unpairing on one side leaves the other side listing the pairing.
- Fix: add an `Unpair` message sent before the local delete; on receipt remove the entry and
  close the session.

**L15 · Low · Phone image clips are always saved as `.png`** — **Won't fix** (2026-11-22): clipboard sync becomes text only (D1); remove image clip handling instead (WP1 item 3).
- Where: `core/src/ffi.rs:607`; `Activities.kt:432-436`.
- Fix: sniff the magic bytes on the desktop and use the right extension.

### C — Core: files, sync, mounts, adb

**C1 · High · Move or copy can `rm -rf` a storage root, the source or its parent** — **Fixed** (2026-12-04)
- Where: `core/src/webdav.rs:632-651`; `core/src/files.rs:140-141`; `core/src/fusefs.rs:454`.
- Problem: `move_copy` checks only that the destination exists, then calls `move_replace`,
  which runs `rm -rf <to> && mv <from> <to>`. A destination that is a volume root, the source
  itself or an ancestor of the source is deleted first. Android's shared storage is
  case-insensitive, so a case-only rename may take the same path and delete the only copy (NV).
- Fix: in `move_copy` and `PhoneFuse::rename` reject a destination that is a volume root, equal
  to the source or an ancestor of it; treat a case-only rename as a rename through a temp name.
  In `move_replace` use `mv -f` for files, and for directories move the destination aside,
  move, then remove the aside copy.

**C2 · High · Uploads replace the phone file in place (NV on adbd detail)** — **Fixed** (2026-12-04)
- Where: `core/src/files.rs:278-283`; `core/src/adb/mod.rs:358-387`; `core/src/webdav.rs:593-600`.
- Problem: `write_from` pushes straight to the final path. A disconnect, cancel or local read
  error mid-upload leaves a partial file or none. A WebDAV client that drops mid-PUT produces
  a truncated file that is committed as success, because the byte count is never compared with
  the declared size. Affects WebDAV PUT, FUSE save, edit in place, transfers and sync.
- Fix: push to `<dir>/.<name>.droiddeck-part`, check the byte count when the size is known,
  then `mv -f` over the target; remove the part file on any error.

**C3 · High · A failed phone read is served as a complete download** — **Fixed** (2026-12-04)
- Where: `core/src/webdav.rs:477`, `:545-551`.
- Problem: the reader thread's error is discarded and a closed channel is reported as end of
  file. For bodies of 32 KiB or more the response is chunked, so Finder or GVfs keeps the
  truncated file. Smaller bodies and empty-file range requests stall instead.
- Fix: make the channel carry `Result`, return `UnexpectedEof` on a short close so the
  connection is aborted, and answer 416 for ranges that cannot be satisfied.

**C4 · Medium · WebDAV paths accept `.` and `..`**
- **Fixed** (2026-12-04): `resolve()` rejects empty, `.` and `..` segments (URL and Destination); tests.
- Where: `core/src/webdav.rs:43-46`, `:62-71`.
- Problem: paths are percent-decoded and joined without rejecting dot segments, in both the URL
  and the `Destination` header. A request can leave the volume and reach anything the shell
  user can, and `DELETE /<SD volume>/x/..` passes the root check and deletes the SD card root.
- Fix: in `resolve()` return `None` for any segment that is empty, `.` or `..`; compare
  normalised paths in the root checks; add tests.

**C5 · Medium · The WebDAV server has no secret and does not check Host or Origin**
- **Partly fixed** (2026-12-04): requests whose Host isn't loopback (with our port) and any request with Origin get 403 (test added). The random path prefix is not done: every href would need it.
- Where: `core/src/webdav.rs:193`, `:263-325`.
- Problem: it binds 127.0.0.1 on a random port, which keeps the LAN out. Any local process can
  use it, and a web page using DNS rebinding could reach it from a browser (NV).
- Fix: reject requests whose `Host` is not `127.0.0.1:<port>` or `localhost:<port>` and any
  request with an `Origin` header; add a random per-mount path prefix to the mount URL.

**C6 · Medium · Wi-Fi adb fallback is on by default and opens TCP 5555**
- Where: `core/src/ffi.rs:429`, `:455-483`, `:487-519`.
- Problem: every USB plug-in runs `adb tcpip 5555`. adbd then listens on every network the
  phone joins until it reboots. The desktop probes the remembered addresses every 10 s on
  whatever network it is on and runs `adb connect`; legacy TCP adb gives the desktop no way to
  check it reached the right phone, and with auto-sync on the clipboard is pushed to it. The
  adbd restart a few seconds after plug-in also interrupts transfers and mounts that started.
- Fix: make it opt-in (a decision for Hardus, see Part 3). If kept: after connecting, compare
  `ro.serialno` with the stored serial and disconnect on mismatch; skip the adbd restart while
  a transfer or mount is active. Prefer Android's wireless debugging pairing, which
  authenticates both sides.

**C7 · Medium · Link-only and MTP devices vanish from the device list**
- **Fixed** (2026-12-04): `link:`/`mtp:` rows survive `merge_entries` and the stream restart; test `synthetic_rows_survive_adb_changes`.
- Where: `core/src/tracker.rs:169`, `:314`.
- Problem: `merge_entries` drops every serial that is not in the adb list, including the
  synthetic `link:` and `mtp:` rows, and the track loop clears the whole map when the adb
  stream drops. A Wi-Fi-linked phone disappears whenever any adb device changes, until the
  link reconnects. An MTP device disappears for good.
- Fix: keep synthetic rows in a separate map and merge them when a snapshot is taken; add a
  `merge_entries` test with a synthetic row.

**C8 · Medium · Two-way sync sends pulled files back to the phone**
- Where: `core/src/sync.rs:98-124`, `:226-235`, `:268-275`.
- Problem: a pulled file gets the current time as its local mtime while the snapshot records
  the phone's state. The next plan sees a local change and uploads the file again. If the file
  is later deleted on the phone it is uploaded again instead of being proposed for deletion.
  The tests miss this because the fake filesystem returns a fixed mtime.
- Fix: set the local mtime to the phone's mtime after a pull, in the copy and conflict
  branches; make the test filesystem use real mtimes.

**C9 · Medium · The sync trash folder is synced**
- **Fixed** (2026-12-04): `.droiddeck-trash` is skipped; trash entries go under a per-run time-stamped folder; test.
- Where: `core/src/sync.rs:139-141`, `:238-242`.
- Problem: files moved to `.droiddeck-trash` are scanned as new local files and uploaded to the
  phone. A second trashed file with the same path overwrites the first.
- Fix: skip `.droiddeck-trash` in `skip_name`; add a timestamp to trash entries.

**C10 · Medium · More sync data-loss edges**
- **Fixed** (2026-12-04): import copies only when the phone side changed (a desktop edit with no history is a reviewed conflict); a missing root after a sync is an error; an in-sync plan saves its snapshot; conflict copies are numbered; part files removed on failure and downloads keep the phone date; auto-sync errors are logged; a vanished route follows the phone id (`Inner::best`). Tests.
- `core/src/sync.rs:81-87`: phone-to-desktop compares size only and needs no review, so a local
  edit of an imported file is overwritten. Copy only when the phone side changed against the
  snapshot.
- `core/src/sync.rs:145-147`, `:171-173`: a missing root is treated as an empty folder, so an
  unmounted disk proposes deleting everything on the other side. Return an error.
- `core/src/ffi.rs:760`: the snapshot is saved only when actions are applied. A pair that
  starts in sync never gets one, so a later delete is copied back. Save after an empty plan.
- `core/src/sync.rs:249-250`: a conflict copy overwrites an earlier conflict copy.
- `core/src/sync.rs:231-232`, `:253-254`: a failed read leaves the `.droiddeck-part` file.
- `core/src/ffi.rs:762`: auto-sync errors are discarded.
- `core/src/ffi.rs:1863`: sync pairs are keyed by route serial, so they stop when the phone
  moves from USB to Wi-Fi adb. Key by phone id.

**C11 · Medium · FUSE marks a file saved before the upload succeeds** — **Fixed** (2026-12-04)
- Where: `core/src/fusefs.rs:198-203`.
- Problem: `dirty` is cleared before `write_from` runs. If the upload fails, later `release`
  and `fsync` report success and the edit is lost. The whole file is also read into memory.
- Fix: clear `dirty` only after `write_from` returns `Ok`; stream from the cache file.

**C12 · Medium · FUSE `rmdir` deletes non-empty folders** — **Fixed** (2026-12-04)
- Where: `core/src/fusefs.rs:437-439`.
- Problem: `rmdir` calls `unlink`, which is `rm -rf`. POSIX requires `ENOTEMPTY`.
- Fix: add a non-recursive `rmdir` to `PhoneFs` and use it.

**C13 · Medium · Pulls overwrite existing local files without asking** — **Fixed** (2026-12-04)
- Where: `core/src/transfers.rs:395`; `core/src/ffi.rs:1042-1045`, `:1344`.
- Problem: "Copy to computer" replaces a same-named file in the chosen folder. Photo import
  queues one job per photo into one folder, so equal names from two albums collide.
- Fix: add a conflict policy to `pull` and default to rename (`copy_name` exists already).

**C14 · Medium · A failed edit-in-place save is never retried** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:1099-1110`, `:1128-1135`.
- Problem: the watcher advances its "last saved" marker before uploading. If the phone is
  briefly away the save is dropped and only `last_error` is set.
- Fix: advance the marker only on success and retry with backoff while an error is set.

**C15 · Medium · MTP deletes the old object before the new one exists**
- **Fixed** (2026-12-04): `write_from` sends the new object first and deletes the old one after; `move_replace` checks the folder before deleting.
- Where: `core/src/mtp.rs:442-447`, `:495`, `:517-520`.
- Problem: `write_from` deletes the target before reading the source. `move_replace` deletes
  the destination and then calls a rename that refuses cross-folder moves.
- Fix: send first, then delete the old object; check the parents match before deleting.

**C16 · Medium · adb sockets have no timeouts and shutdown waits for them**
- **Fixed** (2026-12-04): adb sockets get 30 s read/write timeouts (shell 10 min; streams none); `AdbServer::run` has a deadline (connect 20 s, others 15 min); `shutdown()` stops the adb server before joining threads.
- Where: `core/src/adb/mod.rs:47-52`, `:125-166`; `core/src/tracker.rs:260-268`; `core/src/ffi.rs:966-970`; `core/src/adb/server.rs:148-153`; `core/src/webdav.rs:668-672`.
- Problem: only `sync()` sets a read timeout. `shell`, `host_query`, `exec_stream` and the
  external `adb` and `mount_webdav` commands can block for ever. `shutdown()` joins threads
  that may be inside those calls, and the Mac calls it on the main thread, so quitting can hang.
- Fix: set read and write timeouts in `connect()`; run external commands with a deadline; kill
  the adb server before joining, or join with a deadline.

**Low**

| ID | Where | Problem | Fix |
| --- | --- | --- | --- |
| C17 | `core/src/files.rs:160` | Delete guard misses SD card roots and aliases (`/storage/XXXX-XXXX`, `/storage/self/primary`, `/mnt/sdcard`) | Refuse any `/storage/<one component>`, `/storage/emulated/<n>` and the known aliases |
| C18 | `core/src/db.rs:160-165`, `:211-214`; `core/src/ffi.rs:1698` | Clipboard and notification history, pairings and `contacts-last.vcf` are plaintext, mode 0644 in a 0755 folder. Nothing reads the vcf. Clip images, `edit/` copies and `thumbs/` are never cleaned | Create the folder 0700 and files 0600; stop writing the vcf; delete clip images with their rows; clean `edit/` when a session ends; cap `thumbs/` **Mostly fixed (2026-12-04):** data folder 0700, database and log 0600, `contacts-last.vcf` no longer written and removed, `pair-qr.png` removed, `thumbs/` capped at 300 MB at start. Clip images are gone with D1 (text only). `edit/` is not cleaned (it can hold unsaved local changes). |
| C19 | `core/src/adb/server.rs:93-96` | **Files deleted 2026-11-22; code part open.** An empty `adb-trace` file from 17 Nov is still in this Mac's data folder, so adb runs with `ADB_TRACE=all`. `$TMPDIR/adb.502.log` is 61 MB and growing and holds shell and clipboard traffic | Delete both (WP0); show the tracing state in Settings and diagnostics; use the configured data dir, not the default one |
| C20 | `core/src/adb/mod.rs:255-257`, `:312-315`; `core/src/mirror.rs:487`; `core/src/photos.rs:88` | Buffers are sized from device-supplied lengths, up to 4 GiB | Cap names at 4096, sync data at 64 KiB, video packets at 16 MiB; skip thumbnails over 64 MB **Fixed (2026-12-04):** names over 4096 bytes refused, video packets over 16 MiB end the stream, no thumbnail for images over 64 MB, link frames not pre-allocated. |
| C21 | `core/src/mirror.rs:379-382`, `:413-418`, `:462-465`, `:497-502` | The video thread keeps the session alive after the UI drops it; `stop()` can block on a stalled write; the handshake has no timeout; over the link, touch and key calls return `Ok` and do nothing since the Accessibility service was removed | Give the thread a `Weak`; add a write timeout and a separate shutdown handle; return `Unsupported` for link input **Input part fixed (2026-12-04, WP11): no input API left; thread, stop and handshake timeout still open (WP5)** |
| C22 | `core/src/tracker.rs:226-244`, `:368-369` | Device-list callbacks run outside the lock from several threads and can arrive out of order | Serialise emits or add a generation counter |
| C23 | `core/src/webdav.rs:198-221` | `stop()` wakes one of six workers; the rest keep the socket and leak on each mount | Call `unblock()` once per worker or loop on `recv_timeout` **Fixed (2026-12-04):** `stop()` unblocks every worker. |
| C24 | `core/src/mtp.rs:376-381`; `core/src/device.rs:333`; `core/src/adb/server.rs:42-51`; `core/src/mirror.rs:35-42`; `core/src/webdav.rs:665`; `core/src/fusefs.rs:485`; `core/src/adb/mod.rs:174` | Predictable MTP temp file; one unquoted `df -k`; adb and scrcpy-server fall back to `vendor/` in any parent folder; the mount point is the phone's name (`..` or empty mounts over a parent, two phones with one name collide); `shell_ok` errors log the full command | Use `tempfile`; quote; debug-only fallbacks; sanitise and de-duplicate mount names; trim commands in errors **Partly fixed (2026-12-04):** MTP temp file is an unnamed `tempfile`. The rest is open. |
| C25 | see list | Smaller correctness items | see list |
| C26 | `core/src/fusefs.rs:331`; `core/src/webdav.rs:198`, `:546` | FUSE `open()` downloads the whole file while the mount waits; six WebDAV workers; each range request re-reads from byte 0; mounts stay after the device leaves | Download in the background; raise the worker count; cache the open file; unmount on disconnect **Partly fixed (2026-12-04):** 12 WebDAV workers. The rest is open. |
| C27 | `core/tests/` | No tests for: sync protocol against a fake server, WebDAV traversal and move/copy edges, truncated PUT and failing GET, `merge_entries` with synthetic rows, sync with real mtimes, transfer cancel, `fusefs.rs` (none at all), `mtp.rs` (layout only) | Add with each fix |

C25 in full:
- `core/src/adb/mod.rs:210`, `:245`: `LIS2` is chosen on the `stat_v2` feature but belongs to `ls_v2` (NV; the S25 is unaffected).
- `core/src/adb/mod.rs:201-205`: `reverse()` ignores its result, so a failed reverse in USB pairing passes silently (NV).
- `core/src/adb/proto.rs:8`: requests over 65535 bytes produce a five-digit length and break framing.
- `core/src/adb/mod.rs:160-163`: a missing exit marker in the shell v1 fallback is read as exit 0.
- `core/src/transfers.rs:313`, `:421`: a dangling symlink aborts a folder push; a FIFO blocks it for ever.
- `core/src/photos.rs:27-30`, `:97`: HEIC, HEIF and DNG are listed as images but cannot be decoded, so each is downloaded in full on every gallery load; a failed encode leaves a corrupt thumbnail that is served from then on.
- `core/src/speedtest.rs:174-195`: an error leaves up to 2 GB of test data on the phone.
- `core/src/fusefs.rs:457-460`: after a folder rename, children return `ENOENT`; `setattr` ignores mtime.
- `core/src/ffi.rs:207-211`, `:1136`: the logger and the edits map are locked while calling back into the UI.
- `core/src/ffi.rs:946`, `:971`: after `shutdown()` a second `start()` gives a core with no auto-sync, no Wi-Fi loop and a dead transfer queue.
- `core/src/ffi.rs:868` with `core/src/adb/server.rs:136-145`: shutdown kills the adb server even when another instance started it.
- `core/src/device.rs:189-195`: `level * 100` can overflow on a phone-supplied value.
- `core/src/device.rs:303-308`: only `XXXX-XXXX` volume ids are detected.
- `core/src/webdav.rs:358-366`: the in-memory store for Finder junk files has no cap.
- `core/src/db.rs:250`: `clip(id)` loads up to 100,000 rows; the `transfers` table is never pruned; there is no schema version.
- `core/src/tracker.rs:45-51`, `:351-372`, `:381`: hints are hard-coded English; device properties are read once and not retried; the battery loop polls `link:` rows through adb.

### M — Mac app

**M1 · High · Errors only show as a toast inside the main window** — **Fixed** (2026-12-04)
- Where: `mac/DroidDeck/AppModel.swift:153`, `:170-177`; `mac/DroidDeck/Views/ContentView.swift:73-81`.
- Problem: a failure from a hotkey, the menu bar, a Service or a notification action (Reply,
  Answer, Dismiss) is invisible when the window is closed or behind. A reply that was never
  sent looks sent.
- Fix: when no main window is visible, show the message with `notifier.showText`. Confirm a
  successful pull the same way.

**M2 · High · The wake handler runs adb on the main thread** — **Fixed** (2026-12-04)
- Where: `mac/DroidDeck/AppModel.swift:122-127`; `core/src/ffi.rs:1535-1549`.
- Problem: `wirelessReconnect()` runs `adb connect` and `adb mdns services` with no timeout on
  the main actor, right after wake when the network is usually down. The UI freezes.
- Fix: run both calls on a background queue a few seconds after wake.

**Medium**

| ID | Where | Problem | Fix |
| --- | --- | --- | --- |
| M3 | `AppModel.swift:200-203` | With auto-sync off, a manual pull only reaches the history list, not the pasteboard | Set a "manual pull pending" flag in `pullClipboard()` and honour it in `receivedClip` **Fixed (2026-12-04, 2026-12-03 audit P2)** |
| M4 | `AppModel.swift:204`, `:211`, `:261-263` | `ignoreNextPasteboard` is set on every received clip but never consumed, because `pasteboardCount` is synced too. The next real copy on the Mac is swallowed: not pushed, not in history | Delete the flag; the count and the core's echo guard are enough **Fixed (2026-12-04, 2026-12-03 audit P2)** |
| M5 | `AppModel.swift:236-238`; `Views/SettingsView.swift:48`, `:148-154` | Link state goes to `model.log`, which no view shows. `lastError` appears only in Settings, loaded on open | Publish link status from `AppModel`; badge the device card; offer "Pair again" on a pin mismatch **Fixed (2026-12-04).** |
| M6 | `Views/ContentView.swift:64-66`; `Views/DevicesView.swift:273` | Pull is enabled for link-only and MTP devices | After WP1, enable when adb is ready or the phone's protocol is 2 or higher; otherwise disable with a tooltip **Fixed (2026-12-04, 2026-12-03 audit P2)** |
| M7 | `AppModel.swift:236-238`; `Views/ContentView.swift:39-41`; `Views/DevicesView.swift:264-269` | Call banner, now-playing block and live notifications stay after the link drops | Clear them for that phone on disconnect (match by link id and by adb serial) **Won't fix (2026-12-04): notifications, calls and media were removed** |
| M8 | `Views/SettingsView.swift:55` | Unpair is one click, no confirmation, errors swallowed by `try?` | Confirmation dialog; show errors; send `Unpair` first (L14) **Fixed (2026-12-04).** |
| M9 | `AppModel.swift:264-265` | Passwords copied from a password manager are pushed to the phone and stored in history | Skip pasteboards with `org.nspasteboard.ConcealedType`, `TransientType` or `AutoGeneratedType` **Fixed (2026-12-04, 2026-12-03 audit P2)** |
| M10 | `Views/FilesView.swift:180-181`, `:243-257`; `Views/PhotosView.swift:160`; `core/src/ffi.rs:691-712` | Phone files are opened with the default handler and carry no quarantine flag | Set `com.apple.quarantine` on pulled and received files; confirm before opening executable types **Fixed (2026-12-04).** |
| M11 | `AppModel.swift:305-310`; `core/src/ffi.rs:1171-1173` | After a Finder eject, "Open phone in file manager" opens the empty local mount folder; files dropped there stay on the Mac | Check the mount is live and remount; add Unmount **Fixed (2026-12-04).** |
| M12 | `Views/MirrorView.swift:96`, `:107-113`, `:174` | Setting the default quality in `onAppear` fires `onChange`, which restarts while the first start is in flight: two sessions (NV with a log line) | Add a start generation or `starting` flag **Fixed (2026-12-04).** |
| M13 | `Views/MirrorView.swift:128`, `:188`, `:205-209` | Closing a mirror window while it connects leaks a running session | Keep a `cancelled` flag and stop the session when the start completes **Fixed (2026-12-04).** |
| M14 | `AppModel.swift:192`, `:215`, `:222`; `Notifier.swift:35`; `Views/ManageViews.swift:268` | Selection, notifications, calls and sync pairs are keyed by route serial. A USB to Wi-Fi switch resets the selection; with two phones the next action goes to the other one | Key by phone id or link device id **Fixed (2026-12-04).** |
| M15 | `Views/ClipboardView.swift:16`; `Views/SettingsView.swift:30`; `Views/DevicesView.swift:221` | adb work on the main thread (auto-sync toggle, battery refresh) | Use `model.run` **Fixed (2026-12-04).** |
| M16 | `Views/PhotosView.swift:109-115`; `core/src/photos.rs:78-91` | Each thumbnail pulls the whole original on Swift's shared thread pool and starves other tasks | Use a bounded queue **Fixed (2026-12-04).** |
| M17 | `Notifier.swift:53-57`, `:75` | Two new notification layouts registered close together overwrite each other; Reply and action buttons go missing until restart | Keep the set in memory under the lock and register synchronously **Won't fix (2026-12-04): notifications, calls and media were removed** **Won't fix (2026-12-04): notification layouts were removed with phone notifications (D6).** |
| M18 | `Views/FilesView.swift:178-184`; `core/src/ffi.rs:1143-1146` | A failed edit-in-place save is only logged; there is no list of edit sessions | Show `last_error` as a notification; list sessions **Fixed (2026-12-04).** |
| M19 | `Views/FilesView.swift:141-153` | A slow listing can overwrite a newer one, so the rows shown are not the folder that New folder and Upload act on | Guard the completion with the path and serial **Fixed (2026-12-04).** |
| M20 | `Views/FilesView.swift:196-200` | "Install APK" installs whatever is at `$TMPDIR/<name>` even when the pull failed | Require the transfer to be done; use a unique temp folder |
| M21 | about 126 literals, for example `ContentView.swift:16`, `:21-24`; `DevicesView.swift:7-11`; `MirrorView.swift:138-146`; most of `SettingsView.swift` | The Afrikaans UI is partial; these strings were never given keys | Move them to keys (WP10) **Fixed (2026-12-04).** |
| M22 | `mac/project.yml:29-32` | Ad-hoc signing, hardened runtime off. macOS privacy grants may need approving again after each build (NV) | Sign with the personal-team identity (decision for Hardus) **Partly fixed (2026-12-04): signed with the Apple Development identity, team 4CJC3Z3922 (D5); hardened runtime still off.** |

**Low**

| ID | Where | Problem | Fix |
| --- | --- | --- | --- |
| M23 | `HotKeys.swift:19-24`, `:31` | A failed hotkey registration is ignored | Check the status, show a hint **Fixed (2026-12-04).** |
| M24 | `Views/ManageViews.swift:332-337`; `Views/MirrorView.swift:567-575` | Spinners stay 30–60 s after an immediate failure | Add an `onError` to `run` **Fixed (2026-12-04).** |
| M25 | `Views/SettingsView.swift:21-29`, `:136` | Opening Settings shows "Restart to apply the language" and rewrites settings | Load before attaching `onChange` **Fixed (2026-12-04).** |
| M26 | `Views/MirrorView.swift:140-145` | Button modifiers are attached to the tip text, so Mirror is never disabled for MTP | Move them to the button **Fixed (2026-12-04, WP11): the tip line between the button and its modifiers is gone** |
| M27 | `Views/DevicesView.swift:279-282`; `DroidDeckApp.swift:10` | "Open DroidDeck" makes a new window each time | Use a single `Window` scene **Fixed (2026-12-04).** |
| M28 | `DroidDeckApp.swift:68-75`; `Views/ContentView.swift:153`; `AppModel.swift:312-318` | A dropped or opened APK installs with no confirmation | Confirm with file name and phone **Fixed (2026-12-04).** |
| M29 | several | Drops outside the Files table are discarded; no pairing expiry countdown; "Sent" shows when queued; fixed 1.5 s refresh; no show-hidden toggle; sync-pair errors swallowed; drag-out temp folders never cleaned; no UI for `unmount`, `updateCompanion`, `findPhone`, `openUrlOnPhone` | Fix as met |
| M30 | `mac/project.yml:56-71` | The build only warns when adb or scrcpy-server is missing. Installed app is build 29, `releases/mac` holds 31, HEAD is commit 34 | Fail the build; rebuild after the fixes |

### A — Android app

**A1 · High · The phone can replace its own key without being reinstalled (NV)**
- **Fixed** (2026-12-04): a missing key is re-checked and never silently replaced while desktops are paired; the fingerprint is stored and checked at start; Home warns.
- Where: `link/Identity.kt:34`.
- Problem: `ensure()` generates a new key whenever `containsAlias` is false. Android returns
  false on Keystore errors as well as on "not found". One transient failure would change the
  certificate and make every desktop pairing stale with no trace.
- Fix: store the certificate fingerprint in prefs when the key is created. If prefs hold a
  fingerprint but the alias is missing, retry and show an error; do not generate while
  desktops are paired. If the stored and actual fingerprints differ, tell the user.

**Medium**

| ID | Where | Problem | Fix |
| --- | --- | --- | --- |
| A2 | `AndroidManifest.xml:58-63`; `Activities.kt:302-319` | `PairActivity` is exported and browsable for `droiddeck://pair`. A link on a web page or in any app opens the dialog with the attacker's host, certificate and chosen name; one tap on Pair trusts it. Anyone holding that key who reaches port 47100 gets files, contacts, notifications and clipboard writes | Remove the VIEW/BROWSABLE filter (the scanner and the desktop use the explicit component); show the hosts; accept only private-range or loopback IPs **Fixed** (2026-12-04): no BROWSABLE filter on `PairActivity` (still exported for `am start -n`); only loopback, private, link-local, 100.64/10 and ULA hosts, shown in the dialog. The phone camera app can no longer open pairing QR codes; use DroidDeck's scanner. |
| A3 | **Install part fixed 2026-11-22.** `scripts/build-apk.sh:49-51`; `LinkService.kt:163-167` | `--install` runs plain `adb install -r` on the default adb port. It installs for every user, recreating the Dual Messenger clone, whose service competes for port 47100; the real app then loops on a bind error with no hint (NV on the phone). The uncommitted edit changes only the comment | `"$ADB" -P 5038 install -r --user current`; do not start `LinkService` unless running as the main user; show bind failures in the status notification |
| A4 | `Activities.kt:205`; `LinkService.kt:64` | Removing a desktop does not close its live session, so it keeps full access until the socket drops | Store the fingerprint in `Session`; close matching sessions on remove **Fixed** (2026-12-04): removing a desktop (after confirmation) closes its sockets via `LinkService.dropDesktop`; trust re-checked after the first frame. |
| A5 | `LinkService.kt:389-390`, `:398-399` | `MOVE_REPLACE` deletes the destination before the rename and has no root guard. The delete guard compares raw paths, so `/sdcard/.`, `/storage/self/primary` and SD roots pass | Compare canonical paths with the storage volume roots for delete and for the move target; move the target aside or use `Files.move(REPLACE_EXISTING)` **Fixed** (2026-12-04, P4/P5). |
| A6 | `LinkService.kt:160-167` | After an accept error the old listener is never closed, so the next bind fails for ever. An `OutOfMemoryError` kills the server thread while the notification still says ready | Close in `finally`; catch `Throwable` **Fixed** (2026-12-04): `serve()` catches Throwable, closes the listener in `finally`, shows bind errors in the notification. |
| A7 | `LinkService.kt:206-209`, `:268-275`, `:289-292` | An exception in any handler drops the control link. Contacts and Apps run in bare threads, so an exception there crashes the app. A very large desktop clip can exceed the binder limit and crash (NV). An image-only clip sets the phone clipboard to empty | Wrap `dispatch` and workers in `runCatching` and reply with `ErrorReply`; cap text size; ignore empty text **Fixed** (2026-12-04): failing handlers reply with an error; Contacts, Apps, Files run on a worker pool; clips over 200,000 characters refused. |
| A8 | `LinkService.kt:271` | File operations run on the control read thread. A long copy or delete stops ping replies and the desktop drops the link after 35 s | Run on a worker thread **Fixed** (2026-12-04, P4; now through the same worker wrapper). |
| A9 | `DroidDeckApp.kt:38`, `:112-115`; `AndroidManifest.xml:131-138` | `startForegroundService` is called on every process start and for any intent sent to the exported `BootReceiver`. From the background it throws on Android 12+ unless the app is exempt from battery optimisation (NV) | try/catch; check `intent.action` in the receiver **Fixed** (2026-12-04): background-start error caught; `BootReceiver` only on BOOT_COMPLETED / MY_PACKAGE_REPLACED. |
| A10 | `NotificationService.kt:151`, `:163`, `:190` | Opening a notification or an activity-type action from the desktop is probably blocked on Android 14+, because the send does not opt in to background activity start (NV) | Send with `ActivityOptions` allowing background activity start **Won't fix (2026-12-04): notifications, calls and media were removed** |
| A11 | `LinkService.kt:203-204`, `:219`; `NotificationService.kt:38-46` | If the notification listener binds after the desktop connects, the desktop shows "no notification access" and no backlog until it reconnects. The listener never asks to be rebound | Resend on listener connect; send a fresh Hello; call `requestRebind` **Won't fix (2026-12-04): notifications, calls and media were removed** |
| A12 | `LinkService.kt:128-145` | NSD is registered once and a failure is only logged. No network callback, no multicast lock (NV on the S25 with the screen off) | Retry with backoff; re-register on network change **Partly fixed** (2026-12-04): NSD retries with backoff and re-registers on network changes; no multicast lock (battery). |

**Low**

| ID | Where | Problem | Fix |
| --- | --- | --- | --- |
| A13 | `DroidDeckApp.kt:59`; `Activities.kt:444` | "Send clipboard" says Sent without sending when the text equals the last desktop push; an empty clipboard shows "No desktop connected" | Part of L3; add a "Clipboard is empty" string **Fixed (2026-12-04, 2026-12-03 audit P2)** |
| A14 | `LinkService.kt:153`, `:160-161`, `:174` | Binds all interfaces including mobile data and VPN; one thread per accepted socket, unlimited, each up to 60 s before the handshake | Bounded executor; 10 s handshake limit **Partly fixed** (2026-12-04): at most 32 handshakes at once, 10 s for handshake and first frame. Still binds every interface (Tailscale). |
| A15 | `AndroidManifest.xml:57`; `Activities.kt:295-320` | `PairActivity` is `singleTask` without `onNewIntent`: a second code is ignored and the old token fails; the socket is not closed on error | Handle `onNewIntent`; close in `finally` **Fixed** (2026-12-04): `onNewIntent`, newer code not closed by an older attempt, socket closed in `finally`. |
| A16 | `LinkService.kt:439`, `:458-459`; `SelfUpdate.kt:75`; `ScreenMirror.kt:61-77` | Part files are left after a failed upload; the update rename result is ignored; a failed mirror start can leave the projection running | Delete in `catch`; check the rename; widen the `try` **Fixed** (2026-12-04): update rename checked; mirroring has one try/finally that stops the projection and tells the desktop why. |
| A17 | `DroidDeckApp.kt:88`; `NotificationService.kt:204`; `LinkService.kt:106`; `Activities.kt:421-447`, `:433` | Find-phone stop timer never cancelled; session listener added on every connect; device-id file write not retried; `ClipboardActivity` never finishes if it never gets focus; image bytes read on the main thread | Fix as met **Fixed** (2026-12-04) except the session-listener part (won't fix: `NotificationService` removed, D6): find-phone timer replaced, device-id write retried, `ClipboardActivity` gives up after 3 s. |
| A18 | `AndroidManifest.xml:35` | No `dataExtractionRules`: a phone-to-phone transfer may copy the prefs without the key (NV) | Exclude the prefs **Fixed** (2026-12-04): `data_extraction_rules.xml` keeps everything out of cloud backup and device transfer. |
| A19 | `LinkService.kt:278`, `:346` | `InputEvent` and `PhoneCommand.LOCK` are silently ignored | Reply with `ErrorReply`; hide controls on the desktops for link mirroring **Fixed (2026-12-04, WP11): input removed altogether** |
| A20 | `Activities.kt:279`, `:306`, `:309`, `:325`, `:355`; `SelfUpdate.kt:95-103`, `:207`; `ScreenMirror.kt:55-56`; manifest lines 6, 7, 9, 24 | Hard-coded English strings; four unused permissions | Move to resources; remove the permissions **Fixed** (2026-12-04): strings in resources with Afrikaans; unused permissions removed. |
| A21 | `android/app/build.gradle.kts:29`; `Activities.kt:472-473`; `SelfUpdate.kt:143` | minSdk 30 with API 31 and 33 calls | Raise minSdk to 33 **Fixed** (2026-12-04): minSdk 33. |
| A22 | `android/app/build.gradle.kts:19-21`, `:66-68` | versionCode falls back to 1 when git fails; debug and release share an applicationId. Both push towards an uninstall, which wipes the key and every pairing | Fail the build without a count; document that an uninstall means re-pairing **Fixed** (2026-12-04): Gradle fails without a commit count or `DROIDDECK_VERSION_CODE`; uninstall warning in `android/README.md`. |
| A23 | `link/Store.kt:18-21` | The device id getter is not synchronised; two first-run callers can create two ids | Synchronise; write with `commit()` **Fixed** (2026-12-04): `Store.deviceId` synchronised and written with `commit()`. |

### F — Fedora app

**F1 · High · Clipboard hotkeys and background sync probably only work while the window is focused (NV)** — **Fixed in code** (2026-12-04, GNOME extension; Hardus to test on the laptop)
- Where: `linux/src/main.rs:145-157`, `:252-256`, `:657-658`; promised in `docs/INSTALL.md:50-52`.
- Problem: on Wayland only the focused client may read or set the selection. The
  `--push-clipboard` hotkey reads while unfocused, and a clip arriving from the phone is set
  while unfocused. `last_clip_set` is updated anyway, so it is never applied on focus.
- Fix: keep a pending clip and a pending action; apply them in the `is_active` handler
  (`main.rs:571-575`); for the command-line flags, present the window first.

**Medium**

| ID | Where | Problem | Fix |
| --- | --- | --- | --- |
| F2 | `linux/src/main.rs:113-119`, `:159-162`, `:252` | Errors are toasts inside the window only; a manual pull is dropped when auto-sync is off | Send a `gio::Notification` for command-line actions; always apply a manual pull **Fixed (2026-12-04, P2): manual pull always applied; messages become system notifications while the window is hidden** |
| F3 | `linux/src/main.rs:219-222` | "Open phone in file manager" passes a bare path to a URI launcher, so Nautilus never opens for the FUSE mount; the error is discarded | Use `gio::File::for_path(..).uri()`; toast errors **Fixed (2026-12-04).** |
| F4 | `linux/droiddeck.desktop:7`, `:16`; `linux/src/main.rs:670-674` | "Open with DroidDeck" on an APK installs it at once with no window and no confirmation; other files are pushed silently | Present the window and confirm **Fixed (2026-12-04).** |
| F5 | `linux/src/pages.rs:982-1001`; `linux/src/main.rs:125` | Photos refresh starts up to 600 threads, each pulling a full original into memory | Bounded worker queue; no per-thumbnail toasts **Fixed (2026-12-04).** |
| F6 | `linux/src/pages.rs:155-158` | Every transfer event rebuilds every row. Importing 2,000 photos freezes the UI | Update one row by id; prune finished entries |
| F7 | `linux/src/mirror.rs:70-73`, `:145-160`; `linux/src/webcam.rs:156-158` | After the stream ends on its own, Start does nothing until Stop is pressed. No GStreamer bus watch, so a missing decoder is a black picture with no message | Send a typed stopped event; add a bus watch **Fixed (2026-12-04).** |
| F8 | `linux/src/mirror.rs:145-147`, `:179-186`, `:328`; `linux/src/webcam.rs:155-207` | A second Start, or closing during start, leaks a running session and pipeline | Start generation counter **Fixed (2026-12-04).** |
| F9 | `linux/src/main.rs:684-689`; `core/src/fusefs.rs:487-489` | No signal handling: logout or kill leaves a dead FUSE mount and the adb server | Handle SIGTERM, SIGINT and SIGHUP; sweep stale mounts at startup **Fixed (2026-12-04).** |
| F10 | `linux/src/pages.rs:911`, `:1185`, `:1698`, `:1805` | Blocking calls on the GTK thread: auto-sync toggle, diagnostics, a gallery file copy with its error discarded | Wrap in `app.run` **Fixed (2026-12-04).** |

**Low**

| ID | Where | Problem | Fix |
| --- | --- | --- | --- |
| F11 | `linux/src/mirror.rs:237-241` | Releasing a drag outside the video sends no touch-up | Clamp to the frame **Fixed (2026-12-04, WP11): input removed altogether** |
| F12 | `linux/src/pages.rs:1595-1600`, `:1623` | Deleting a sync pair leaves the row; add errors are swallowed | Re-render; toast **Fixed (2026-12-04).** |
| F13 | `linux/src/pages.rs:1719-1733`; `linux/src/main.rs:310-316` | The companion-link list in Settings is built once and never refreshed | Rebuild on pair, link and unpair events **Partly fixed (2026-12-04): Settings list rebuilt on link events, errors shown with Pair again, unpair confirms; the classified `error_kind` is not shown yet.** |
| F14 | `linux/src/pages.rs:1691-1692`; `core/src/ffi.rs:817-818` | Language "System" is stored as empty, which the core reads as English | Treat empty as "detect" **Fixed (2026-12-04).** |
| F15 | `linux/src/pages.rs:736-747`, `:869` | File listings can arrive out of order; rename accepts `/` and empty | Request counter; validate **Fixed (2026-12-04).** |
| F16 | `linux/src/pages.rs:245-253`, `:326-358` | A new notification wipes a half-typed reply; the volume slider is rebuilt during a drag | Update rows in place **Won't fix (2026-12-04): the notifications page and volume slider were removed** **Won't fix (2026-12-04): notifications page and volume slider removed (D6).** |
| F17 | `linux/src/pages.rs:967`, `:1006`, `:1024` | Lists loaded for phone A act on phone B after a selection change; header buttons are always enabled | Store the serial with each list; clear on device change **Fixed (2026-12-04).** |
| F18 | `linux/src/mirror.rs:105-106` | Mirror quality is chosen when the window is built, before devices exist, so it always starts on Fast | Choose in the Start handler **Fixed (2026-12-04).** |
| F19 | `linux/src/webcam.rs:243-244` | Webcam recording uses a predictable world-readable file in `/tmp` | Record under `~/Videos/DroidDeck` or the cache dir, mode 0600 **Fixed (2026-12-04).** |
| F20 | `core/src/db.rs:9-15`; `core/src/link/tls.rs:57-68` | Same data-folder and identity issues as C18 and L9, on `~/.local/share/droiddeck` | Same fixes **Fixed (2026-12-04) (core makes the data folder private; identity never silently regenerated).** |
| F21 | `core/src/fusefs.rs:485`, `:496-508`; `linux/src/pages.rs:712` | Mounts on every connect; adds a Nautilus bookmark each time and never removes it; never unmounts on disconnect | Mount on demand; manage the bookmark **Fixed (2026-12-04).** |
| F22 | `linux/packaging/rpm/droiddeck.spec:26-31`, `:44-49`; `scripts/build-rpm.sh:49`, `:54` | `h264parse` needs `gstreamer1-plugins-bad-free`, which is not listed; the libav alternative has no H.264 decoder on stock Fedora (NV: `gst-inspect-1.0 h264parse openh264dec`). The udev rule is not shipped. The RPM carries all of platform-tools and a second NOTICE file, about 11.6 MB unused | Add the two Recommends; ship the rule if the laptop shows "no permissions"; ship only `adb` **Fixed (2026-12-04) (only adb shipped; GStreamer plugins recommended; udev rule only if the laptop shows "no permissions").** |
| F23 | `linux/data/send-to-phone.sh:6` | File names with `*`, `?` or `[` are glob-expanded | `set -f` **Fixed (2026-12-04).** |
| F24 | `linux/src/pages.rs:187`, `:361-377`; `linux/src/main.rs:323-327`, `:600-606`; `linux/src/mirror.rs:90`; `linux/src/webcam.rs:86`, `:93`, `:211-216` | Unescaped markup in the clip subtitle; every core warning becomes a toast; a start failure prints to stderr only; a failed `gst::init` leads to a panic; clicking Pair twice kills the new session; webcam device list read once; live rotation may break the sink (NV) | Fix as met **Fixed (2026-12-04).** |
| F25 | `linux/src/pages.rs`, `main.rs`, `mirror.rs`, `webcam.rs` | Missing against the Mac: Contacts page, clear finished transfers, clear notification history, link Reconnect, device picker, call banner, background indicator. About 140 hard-coded English strings | WP7 and WP10 **Fixed (2026-12-04) (call banner and notification history won't fix, D6).** |

### B — Build, release and docs

| ID | Sev | Where | Problem | Fix |
| --- | --- | --- | --- | --- |
| B1 | Medium | `scripts/fetch-platform-tools.sh:25-30`; `scripts/build-rpm.sh:25-27` | adb is downloaded as "latest" with no version pin and no checksum, cached indefinitely, and shipped root-owned in the RPM. The scrcpy-server script does this correctly | Pin `platform-tools_r<ver>` with a SHA-256 per OS; fail on mismatch; print the adb version in the release commit **Fixed (2026-12-04):** platform-tools pinned to r37.0.1 with SHA-256 per OS, mismatch fails; the RPM ships only `adb` (D3). |
| B2 | Medium | `scripts/release-linux.sh:29-32`, `:48-49` | No lock. Two sessions releasing at once can publish the older build over the newer one | Lock with `mkdir .git/release-linux.lock`; refuse when `releases/linux` already holds a newer release **Fixed (2026-12-04):** `mkdir` lock; refuses to replace a newer RPM. |
| B3 | Medium | `releases/` | Binaries are committed: APK 46 MB, Mac zip 14.5 MB, RPM 10.6 MB. `.git` is 55 MB after three days and grows about 10.6 MB per Fedora change. The APK is close to GitHub's 50 MB warning | Decision for Hardus, see Part 3 **Partly (2026-12-04):** D3 applied: the RPM ships only adb and one NOTICE. The long-term choice is still open. |
| B4 | Medium | **Install line fixed 2026-11-22.** `scripts/build-apk.sh:49-51` | Same as A3: wrong adb port and no `--user current`. No script builds or names the files in `releases/android` and `releases/mac` | Fix the line; add `release-android.sh` and `release-mac.sh` |
| B5 | Low | `scripts/release-linux.sh:58-60` | A failed push ends the script without saying "not pushed". No fetch before the 5-minute build | Fetch and stop if behind; print the push failure; on re-run just push **Fixed (2026-12-04):** fetches and stops if behind; a failed push says "NOT pushed". |
| B6 | Low | `scripts/release-linux.sh:29`, `:50-56` | HEAD is not re-checked after the build, and uncommitted Fedora changes are not flagged, so an RPM can miss the change it was built for | Warn on dirty Fedora paths at start; compare HEAD after the build **Fixed (2026-12-04):** warns about uncommitted Fedora paths; stops if HEAD moved during the build. |
| B7 | Low | `scripts/release-linux.sh:37`; `scripts/build-core-mac.sh:17`, `:21` | Tests and Mac core builds run without `--locked` | Add `--locked` **Fixed (2026-12-04):** `--locked` in release tests and Mac core builds. |
| B8 | Low | `scripts/release-linux.sh:43-46` | The smoke test runs `--version` as root: it proves libraries resolve, not that the window builds or adb runs | Assert `adb version`; start the app headless as a normal user **Open:** the smoke test still runs only `--version`. |
| B9 | Low | `scripts/release-linux.sh:38-39` | `die "no RPM was built"` cannot be reached under `set -e` | Use a nullglob array **Fixed (2026-12-04):** nullglob array. |
| B10 | Low | `../buildhost/Dockerfile:4`; `android/gradle/wrapper/gradle-wrapper.properties:3` | Container image and Rust are unpinned; no Gradle distribution checksum | Record versions in the release commit; add the checksum **Partly (2026-12-04):** Gradle distribution SHA-256 added; container and Rust still unpinned. |
| B11 | Low | `THIRD_PARTY_NOTICES.md:7`; `licenses/README.md:5-8` | Platform-tools is labelled Apache 2.0 (the binary download has its own terms, NV); crate licence texts are not shipped. Matters only if the repo goes public | Correct the notice **Fixed (2026-12-04):** notice names Google's Platform-Tools terms; scrcpy row no longer says remote control. |
| B12 | Low | docs | Docs drift, table below | WP9 **Fixed (2026-12-04):** all 11 docs-drift rows (README, docs/BUILD, INSTALL, PLAN, android/README, releases/README, .gitignore). Fedora mirroring actually starts Balanced over USB, Fast over Wi-Fi. |

Docs drift:

| Claim | Reality |
| --- | --- |
| `README.md:13`, `docs/BUILD.md:9`, `:84`: Fedora app "not yet run on Fedora" | RPMs are built for and installed on the laptop (`CLAUDE.md`) |
| `docs/PLAN.md:115`, `README.md:28`: built on Fedora, installed to `~/.local/bin` | RPM built on the Mac |
| `docs/INSTALL.md:48`: install from `~/Builds/incoming/` | `git pull`, then `sudo dnf install ./releases/linux/<rpm>` |
| `docs/PLAN.md:75`, `:99`; `docs/BUILD.md:55`; `android/README.md:11`, `:21`; `proto/droiddeck.proto:233`; `core/src/ffi.rs:1724`; `core/examples/e2e.rs:438-463`: Accessibility remote control | Removed in `39cbd4c`; `RemoteControl.kt` does not exist; the 34-check e2e result no longer holds |
| `CLAUDE.md:36-37`, `releases/README.md:3-4`, `README.md:5`: no in-app updater | `SelfUpdate.kt` and `update_companion` exist (no desktop UI calls it) |
| `README.md:40`, `docs/BUILD.md:168`, `docs/INSTALL.md:14`: `adb install -r` | Must be `adb install -r --user current` |
| `README.md:10`, `docs/BUILD.md:7`: 59 tests | 66 |
| `docs/INSTALL.md:40`: USB mirroring starts on Balanced | Mac starts Sharp; Fedora starts Fast (F18) |
| `proto/droiddeck.proto:1-3`: "hand-written prost structs in core/src/link/proto.rs" | Generated by `core/build.rs`; that file does not exist |
| `.gitignore:40-41`: RPMs go to `/dist/` | They go to `releases/linux`; `dist/` holds a stale 10.6 MB RPM |
| `docs/BUILD.md:87`: dnf line | Lacks `gstreamer1-plugins-bad-free` and `fuse3` |

### Checked and found fine

- **Link security:** TLS 1.3 only, both sides authenticated on every connection (control, bulk,
  mirror, update), pinned by certificate SHA-256. The pairing token is 128 random bits, single
  use, valid 10 minutes. Nothing on the phone listens for pairing.
- **Shell and SQL:** every `adb shell` string goes through `shell_quote` (one harmless
  exception in C24). Every SQL statement is parameterised. No Swift or GTK code builds shell
  strings.
- **Phone update channel:** the phone checks package name, signing key and version, and
  Android's installer asks the user. Only paired desktops can reach it.
- **Android components:** everything exported is either the launcher, protected by a system
  BIND permission, or sends only to paired desktops, except `PairActivity` (A2) and
  `BootReceiver` (A9). `allowBackup` is off. No clipboard, notification or contact content is
  logged.
- **Secrets:** no keystore, `local.properties`, key or password is tracked or in git history.
- **Scripts:** all use `set -euo pipefail` and quote paths, so the space in "Coding Projects"
  is handled. `release-linux.sh` builds from a clean clone and commits only `releases/linux`,
  so it cannot commit another session's edits.
- **Mac:** no sandbox by design; all core callbacks hop to the main thread; generated bindings
  match `ffi.rs`; English and Afrikaans key sets are identical.
- **Fedora:** almost all core calls run off the GTK thread; FUSE uses `nodev,nosuid` with no
  `allow_other`; the RPM has no scriptlets and nothing setuid.

---

## Part 3 — Fix plan

Work packages are in the order to do them, except WP11 (remove remote control), which goes
before or with WP1. Each is one or a few commits. WP1 and WP2 fix what Hardus reported; WP3
and WP4 are the data-loss and security work; the rest is robustness.

### Decisions (Hardus, 2026-11-22)

| # | Question | Decision |
| --- | --- | --- |
| D1 | How should phone → desktop clipboard work? | **Automatic, both ways, text only**, whenever the phone is unlocked and reachable over the same Wi-Fi or over Tailscale. Images are not synced. See WP1 |
| D2 | Wi-Fi adb fallback (C6): on by default or opt-in? | **Stays on.** Follows from D1: Android lets only the focused app, the keyboard app or the shell user read the clipboard in the background, so automatic phone → desktop sync needs the shell-user helper, which needs adb over the network. Harden it instead (WP4 item 3) |
| D3 | Release binaries in git (B3) | **Trim the RPM now** (WP0 item 5). The longer-term choice (release assets, LFS or Tailscale copy) is still open |
| D4 | Remote control | **Remove all remote-control features**; they interfere with Hardus's banking app. Mirroring stays view-only. See WP11 |
| D6 | On-phone agent (2026-12-04) | **Hardus reversed part of D4:** DroidDeck gets an on-phone agent with its own Accessibility service ("Agent control"), off by default, with a one-tap Quick Settings tile and a notification "Turn off" button, because the banking app is fine while that service is off. Mirroring stays view-only and nothing else injects input. See `android/README.md` |
| D5 | Mac signing (M22) | **Yes: sign with Hardus's free Apple ID personal team** instead of ad-hoc. See WP6 |

**Banking app (answered by Hardus, 2026-11-22):** the banking app refused to start only while
DroidDeck's Accessibility "remote control" service was switched on, saying an app from outside
the Play Store was installed. With that service off it starts normally, and other sideloaded
apps and USB debugging do not bother it. So D1's design (adb over Wi-Fi and Tailscale) is fine.
The Accessibility service is already gone (`39cbd4c`); WP11 removes what is left of remote
control. Never add an AccessibilityService back. **Superseded 2026-12-04 by D6:** the agent's "Agent control" service is the one exception, off by default and switched off before banking. Keep the overlay removal in WP11 as a
precaution, and if the banking app ever objects again, check the overlay grant first.

### WP0 — Housekeeping, no code

1. ~~Delete `~/Library/Application Support/DroidDeck/adb-trace` and `$TMPDIR/adb.502.log`~~
   Done 2026-11-22 (see Fix notes). The running adb server keeps tracing until DroidDeck is
   quit and reopened.
2. With the phone on USB: `adb -P 5038 shell pm list packages --user 95 | grep droiddeck`. If it
   lists the app, remove only the clone: `adb -P 5038 shell pm uninstall --user 95 za.co.hbit.droiddeck`.
3. Delete the stale `dist/droiddeck-0.1.0-20*.rpm` and the `/dist/` lines in `.gitignore`.
4. Add to `CLAUDE.md` under "Other rules": install the phone app only with
   `adb -P 5038 install -r --user current`; never uninstall it, because that wipes the phone's
   key and every pairing.
5. **Trim the RPM (D3, F22).** In `scripts/build-rpm.sh` ship only `platform-tools/adb` (check
   with `ldd` in the container whether it needs `lib64/libc++.so`; ship that too if so) plus
   one copy of `NOTICE.txt`; drop the second NOTICE copy (`build-rpm.sh:54`). Update
   `scripts/release-linux.sh:44` and the `find_adb` path if the layout changes. Run
   `scripts/release-linux.sh` and report the old and new RPM sizes to Hardus (28 is 10.6 MB).

### WP1 — Automatic two-way text clipboard over Wi-Fi and Tailscale (D1)

Fixes L1, L3, L4, L13, M3, M4, M6, A13, F1 (receive part), F2 (pull part). The banking-app
question is answered under Decisions: adb over the network is fine.

**How it will work.** Desktop → phone already works in the background over both adb and the
link, because Android allows writing the clipboard from a service. Phone → desktop is the hard
direction: the shell-user helper (`android/helper/.../Main.java`) already watches the
clipboard every 400 ms and reports changes, but it only runs over adb. So part A makes adb over
the network always available on Wi-Fi and Tailscale; part B covers the case where adb is not
available.

**Part A — keep the helper running over Wi-Fi and Tailscale**

1. **Tailscale addresses.** `prepare_wifi` (`core/src/ffi.rs:455-483`) already stores the
   phone's LAN and Tailscale (100.64.0.0/10) addresses in `wifi_addrs.<phone id>` and
   `wifi_reconnect_loop` (`:487-519`) already tries them. Order the candidates LAN first, then
   Tailscale, and log which one connected. Confirm on the S25 that adbd on 5555 answers on the
   Tailscale interface (NV).
2. **Helper on every adb route.** When the preferred route of a phone changes (USB → Wi-Fi adb →
   Tailscale adb), start the helper on the new route within 5 s and stop it on the old one
   (`ffi.rs:396-446` handles new and hidden routes; check it also covers a route that replaces
   one that vanished). The helper must restart automatically if its process dies.
3. **Text only.** In the helper, stop emitting `IMG` lines; in the core and both UIs, ignore
   image clips for sync (`clipboard.rs:117-122`, `ffi.rs:603-611`, Mac `receivedClip`, Fedora
   `Ev::Clip`). Keep history entries text-only. Leave the phone's manual "Send" of an image
   working only if trivial; otherwise drop it too.
4. **Unlocked only.** The helper gets no clip while the phone is locked (NV); make it skip
   silently in the watcher and print `ERR locked` for a forced `GET`.
5. **Reboot gap.** Legacy `adb tcpip 5555` is turned off when the phone reboots. After a reboot
   the phone must be plugged in once (or Wireless debugging re-enabled) before automatic sync
   resumes. Show this on the device card ("Plug in once to restore Wi-Fi clipboard sync") when
   the phone is reachable over the link but not over adb.
6. **Echo guards** (L3): automatic sync keeps the guards; a manual Pull or the phone's Send
   button skips them (`manual` flag through `on_phone_clip`, re-emit the existing row on a
   duplicate).
7. **Desktop apps.** Mac: delete `ignoreNextPasteboard` (M4); apply received clips to the
   pasteboard when auto-sync is on and always for a manual pull (M3). Fedora: apply received
   clips when the window gets focus if they could not be set in the background (F1 receive
   part); manual pull always applies (F2).

**Part B — when adb is not available (link only)**

8. Add `message ClipboardRequest {}` as `Envelope` body tag 34; bump `PROTOCOL_VERSION`
   (`core/src/link/mod.rs:26`) and `LinkService.PROTOCOL` to 2 (L13).
9. Phone: on `CLIPBOARD_REQUEST`, if locked reply `ErrorReply("Unlock the phone first")`;
   otherwise post a "Tap to send clipboard" notification that opens `ClipboardActivity` with
   `manual=true`, and reply `ErrorReply("Tap the DroidDeck notification on the phone")`. Do
   **not** use "Display over other apps" to start the activity (D4, WP11).
10. Core `pull_clipboard`: helper `GET` when `adb_ready`, waiting up to 3 s for `TEXT` or `ERR`;
    else `ClipboardRequest` over the link; else a clear error. Pull stays enabled for
    link-only phones (M6).
11. Mac and Fedora: show the device card hint "Clipboard sync from the phone needs Wi-Fi adb"
    while only the link is up.

**Tests:** core unit tests for the manual path and helper `ERR` lines; `core/tests/link.rs`
`fake_phone` answers `ClipboardRequest`; a test that image clips are ignored.

Done when, on the real phone and Mac (and then Hardus on Fedora):
- Phone on the same Wi-Fi, unplugged, unlocked: copy text on the phone, paste on the Mac
  within 2 s, without touching DroidDeck on either side.
- The same with the Mac on another network and both on Tailscale.
- Copy on the Mac, paste on the phone, both cases.
- Copying an image on either side syncs nothing and shows no error.
- Phone locked: nothing syncs and nothing errors; after unlocking, the next copy syncs.
- After a phone reboot without USB, the device card shows the "plug in once" hint.
- After receiving a clip from the phone, the next Mac copy is pushed to the phone (M4).

Releases: Mac build, APK, and the Fedora RPM (`scripts/release-linux.sh`).

### WP2 — Pairing resilience and diagnostics

Fixes L2, L5–L11, L14, M5, M7, M8, A1, A3, A4, A6, A12, A22, A23, F13.

1. **Classify link errors** (`core/src/link/manager.rs`, `core/src/ffi.rs`): add
   `LinkStatus.error_kind` with `PinMismatch`, `Unreachable`, `Refused`, `Timeout`. Emit
   `link_changed` when the kind changes, not only on connect and disconnect.
2. **Detect a reinstalled phone app:** in `refresh_serial_map`, when an adb serial that belongs
   to a stored pairing reports a different `device-id`, set `error_kind = PinMismatch` with the
   text "DroidDeck on this phone was reinstalled. Pair again." and offer `pair_over_usb`.
3. **Addresses (L5):** add `repeated string addrs` to `PairRequest` and `Hello`; store them with
   the pairing; add stored `wifi_addrs.<serial>` as link candidates; keep `adb_serial` when a
   pairing row is replaced.
4. **Connection handling:** connection ids in slots (L7); probe on `reconnect()` (L6); connect
   per device off the tick thread and cache negative `device-id` reads (L8).
5. **Identity safety:** `tls.rs` regenerates only when both files are missing (L9);
   `Identity.kt` stores its fingerprint and refuses to regenerate silently (A1).
6. **Phone service:** close the listener in `finally` and catch `Throwable` (A6); do not start
   `LinkService` outside the main user and show a bind failure in the status notification (A3);
   re-register NSD on network change (A12); close sessions when a desktop is removed (A4);
   synchronise the device id (A23).
7. **Phone UI:** on Home, show each desktop as connected or last seen, and a line for the last
   rejected connection ("A desktop with certificate AB:CD… tried to connect and is not paired").
8. **Unpair message** (L14) with a confirmation on the Mac (M8).
9. **Desktop UI:** Mac and Fedora show link state and the classified error on the device card
   with a "Pair again" button (M5, F13); clear calls, media and live notifications on disconnect
   (M7); call `reconnect()` on network change.
10. **Persistent log** (L10) and delete `pair-qr.png` after pairing (L11).
11. **Build:** `build-apk.sh` uses `-P 5038 install -r --user current` (A3); the Gradle build
    fails when the commit count is unavailable (A22).

Done when:
- Clearing the phone app's data, then plugging in USB, shows "reinstalled, pair again" on the
  Mac within 10 s, and one click re-pairs.
- Pairing over USB, then unplugging, connects over Wi-Fi without mDNS (block UDP 5353 to test).
- Removing the Mac on the phone drops the Mac's link at once and the Mac shows why.
- `droiddeck.log` holds the reason for each link drop.

Releases: Mac build, APK, Fedora RPM.

### WP3 — Stop data loss in file operations

Fixes C1–C4, C8–C15, C17, A5, A16.

1. Shared path guard in `core/src/files.rs`: `is_protected_root(path)` and
   `is_same_or_ancestor(a, b)` on normalised paths. Use it in `delete`, `move_replace`,
   WebDAV `move_copy` and `handle_delete`, FUSE `rename`, `unlink` and `rmdir`, and sync apply.
2. `resolve()` rejects `.`, `..` and empty segments (C4).
3. `move_replace` without `rm -rf` (C1); atomic uploads through a part file (C2); the GET
   channel carries errors (C3).
4. FUSE: clear `dirty` after success, stream the upload, real `rmdir` (C11, C12).
5. Pull conflict policy, default rename (C13). Edit-in-place retry (C14). MTP ordering (C15).
6. Sync: mtime after pull, skip trash, snapshot after an empty plan, missing-root error,
   size-only overwrite, part-file cleanup, surface auto-sync errors, key pairs by phone id
   (C8–C10).
7. Phone `FileOps`: canonical-path guards and safe `MOVE_REPLACE`; delete part files (A5, A16).
8. Tests: every case in C27 that touches these paths. A failing test first for C1, C2, C3, C4,
   C8 and C9.

Done when the new tests pass and, on a real phone with a scratch folder: a WebDAV move onto the
volume root returns 403; unplugging mid-upload leaves the old file intact; unplugging
mid-download makes Finder report an error.

Releases: Mac build, APK, Fedora RPM.

### WP4 — Security hardening

Fixes A2, A14, C5, C6 (after D2), C18, C20, C24, L12, M9, M10, M28, F4, F19, B1.

1. Remove the browsable intent filter from `PairActivity`; accept only private or loopback
   hosts; show the hosts in the dialog (A2).
2. WebDAV: Host and Origin checks and a random path prefix (C5).
3. Wi-Fi adb fallback stays on (D2). Harden it: after `adb connect`, compare `ro.serialno`
   with the stored serial and disconnect on mismatch; only probe addresses on the network the
   phone was prepared on plus Tailscale (100.64.0.0/10); skip the adbd restart while a transfer
   or mount is active (C6).
4. Data folder 0700, files 0600, stop writing `contacts-last.vcf`, clean leftovers (C18).
5. Length caps (C20, L12); bounded pre-handshake threads on the phone (A14).
6. Mac: skip concealed pasteboards (M9); quarantine pulled files (M10); confirm APK installs
   (M28). Fedora: confirm APK installs (F4); private recording file (F19).
7. Pin and checksum platform-tools (B1).

Releases: Mac build, APK, Fedora RPM.

### WP5 — Core robustness

Fixes C7, C16, C19 (code part), C21–C23, C25, C26. Add a test with each fix. Release: RPM and
Mac build.

### WP6 — Mac app

Fixes M1 (rest), M2, M11–M20, M22–M25, M27, M29, M30.

M22 signing (D5, decided yes). The Mac keychain already holds one valid
"Apple Development: <Hardus's Apple ID>" identity (`security find-identity -v -p codesigning`;
take the 10-character team ID from that line). In `mac/project.yml` set
`CODE_SIGN_IDENTITY: "Apple Development"`, `DEVELOPMENT_TEAM: <team ID>`, keep
`CODE_SIGN_STYLE: Manual` unless Xcode needs Automatic, and fix the comment above it. Leave the
sandbox off and hardened runtime off for now. Make sure the bundled `adb` and `scrcpy-server`
are re-signed with the same identity (the bundle script runs before signing; check
`codesign --verify --deep --strict` on the built app). Rebuild, install to `/Applications`,
then check `codesign -dv /Applications/DroidDeck.app` shows the team identifier and not
`Signature=adhoc`. Tell Hardus that macOS may ask once more for Notifications, Local Network
and USB access after the first signed build, and should not ask again after later builds. Mac build
only; no RPM needed.

### WP7 — Fedora app

Fixes F1, F2 (rest), F3, F5–F18, F20–F25 (features), plus the spec changes in F22. F1 must be
tested on the laptop by Hardus: copy on the laptop, press the push hotkey from another app,
paste on the phone; then copy on the phone and paste on the laptop without opening DroidDeck.
Release: RPM.

### WP8 — Android app

Fixes A7–A11, A15, A17–A21. Test A9 and A10 on the S25 (reboot with the app not exempt from
battery optimisation; open a notification from the Mac). Release: APK.

### WP9 — Release process and docs

Fixes B2–B12 and the docs drift table. Apply decision D3. Add `scripts/release-android.sh` and
`scripts/release-mac.sh` modelled on `release-linux.sh`, so `releases/` is never filled by hand.

### WP10 — Translations

Fixes M21, A20 (strings), F25 (strings). Move literals to keys in `core/src/i18n.rs`, the Mac
`Localizable.strings` files and Android `strings.xml`, with Afrikaans for each.

---

### WP11 — Remove remote control (D4) — **Done** (2026-12-04)

Hardus's banking app refused to start while DroidDeck's Accessibility remote-control service
was on (removed in `39cbd4c`). Remove every way
DroidDeck injects input into the phone or draws over other apps. Screen mirroring stays,
view-only. Do this before or together with WP1, because WP1 must not rely on overlays.

1. **scrcpy control off.** `core/src/mirror.rs:102`, `:132-138`: always start scrcpy-server with
   `control=false`. Remove `touch`, `scroll`, `key`, `press`, `text`, `start_app` and the
   control socket (`mirror.rs:462-602`, `:497-502`) and their FFI exports in `core/src/ffi.rs`.
2. **Link input.** Remove `InputEvent` and `PhoneCommand.LOCK` from `proto/droiddeck.proto`;
   mark their tags `reserved`. Remove the no-op handlers (`LinkService.kt:278`, `:346`).
3. **"Phone apps in their own windows"** (`ffi.rs:1755` `new_display`, Mac and Fedora phone-app
   windows) only works with control, so remove the feature and its UI. Confirm with Hardus
   before deleting it if unsure.
4. **Desktop UI.** Mac `MirrorView.swift` and Fedora `linux/src/mirror.rs`: remove mouse,
   scroll and keyboard capture, the navigation buttons (back, home, app switch, notifications)
   and any "control" toggles. Fedora `mirror.rs:237-241` (F11) goes with it.
5. **No overlay permission.** Stop granting it during USB pairing
   (`core/src/ffi.rs:1597-1600` `appops set … SYSTEM_ALERT_WINDOW allow`). Remove
   `SYSTEM_ALERT_WINDOW` from `AndroidManifest.xml:29` and the permission row on the phone's
   Permissions screen. `OPEN_URL` (`LinkService.kt:350-358`) and Wi-Fi mirror consent then
   always use a tappable notification. On the current phone, revoke the grant once:
   `adb -P 5038 shell appops set za.co.hbit.droiddeck SYSTEM_ALERT_WINDOW default`.
6. **Leftovers.** Delete the Accessibility remnants in docs and tests: `docs/PLAN.md:75`, `:99`,
   `docs/BUILD.md:55`, `android/README.md:11`, `:21`, `proto/droiddeck.proto:233`,
   `core/src/ffi.rs:1724`, `core/examples/e2e.rs:438-463`, `core/src/mirror.rs:1-4`, `:333-335`.
   Update the README feature list and `docs/PLAN.md` ("Screen mirroring, view only").
7. Closes A19, C21 (input part), F11, M26 (control part), and the D4 item in the docs table.

Done when: no code path sends input to the phone (grep for `InputEvent`, `control=true`,
`inject`, `SYSTEM_ALERT_WINDOW` finds nothing outside the fix notes); mirroring still works
over USB, Wi-Fi adb and the link; `appops get za.co.hbit.droiddeck SYSTEM_ALERT_WINDOW` on the
phone shows `default`; Hardus confirms the banking app behaves.

Releases: Mac build, APK, Fedora RPM.

---

## Part 4 — Rules for the agent doing the fixes

- Read `CLAUDE.md` first. One branch, `main`. Commit only your own files; another session has
  uncommitted edits in `Activities.kt`, `core/src/apps.rs` and `scripts/build-apk.sh`.
- After any change that reaches the Fedora app (`linux/`, `core/`, `proto/`, `Cargo.*`,
  `scripts/build-rpm.sh`, packaging), commit, run `scripts/release-linux.sh`, and tell Hardus
  the RPM name and the laptop commands. Batch a work package into one release where you can;
  each RPM adds 10 MB to the repo until D3 is settled.
- Every commit that fixes a finding appends an entry to **Fix notes** below: date, agent, the
  finding ids, what was done, how it was verified, the commit subject, what is still open.
  Mark the finding fixed in Part 2 by adding "**Fixed** (date)" after its title. Never delete
  a finding.
- Protocol changes must stay compatible in both directions: unknown bodies are ignored by old
  builds, so always give the user a clear "update the other side" message instead of a timeout.
- Install the phone app with `adb -P 5038 install -r --user current`. Never uninstall it and
  never clear its data; both wipe the phone's key and every pairing.
- `cargo` is at `/opt/homebrew/opt/rustup/bin`; add it to `PATH` as `scripts/build-core-mac.sh`
  does. Run `cargo test -p droiddeck-core --locked` before each commit that touches `core/`.
- For findings marked NV, verify on the device before changing code, and write the result in
  the fix note even when the finding turns out not to be real ("won't fix: not reproducible,
  because …").
- Never run sudo on the laptop.

---

## Fix notes

| Date | Agent / session | Findings | What was done | How verified | Commit | Still open |
| --- | --- | --- | --- | --- | --- | --- |
| 2026-11-22 | Claude (audit session) | C19 (data part) | Deleted the `adb-trace` marker in the Mac data folder and the 61 MB `$TMPDIR/adb.502.log`, with Hardus's go-ahead | `ls` shows both gone | Recorded in "Audit: Hardus's decisions on the fix plan" | The running adb server keeps tracing to the unlinked log until DroidDeck is quit and reopened; the code part of C19 (show tracing state, use the configured data dir) is open |
| 2026-11-22 | Claude (audit session) | A3 (install part), B4 (install line), docs drift (`adb install -r`) | Finished another session's change: `scripts/build-apk.sh --install` now runs `adb -P 5038 install -r --user current`; `core/src/apps.rs` desktop APK install uses `--user current`; README, BUILD, PLAN and android/README say the same. Also committed that session's phone permission-screen refresh fix (`Activities.kt`, `remember(tick, screen)`) | `cargo test -p droiddeck-core --locked`; APK built and installed on the S25 with the script | "Install the phone app for the current user only" | A3: skip `LinkService` outside the main user and show bind failures; B4: `release-android.sh`; checking for a user-95 clone (WP0 item 2) |
| 2026-12-04 | Claude (fix session, 2026-12-03 audit P1) | M7, M17, A10, A11, F16 | Won't fix: notifications, call alerts and now playing were removed at Hardus's request (2026-12-03 audit NT1, D6 b) | See the 2026-12-03 audit's Fix notes | Remove phone notifications, call alerts and now playing; uninstall for the current user only | — |
| 2026-12-04 | Claude (fix session) | WP11: A19, F11, M26, C21 (input part), D4 | Removed every input path: scrcpy always `control=false` (no control socket, `msg` encoders, touch/scroll/key/press/text/paste/display power/rotate/notification panel exports); `InputEvent` and `PhoneCommand.LOCK` removed from the proto (tags reserved); "Phone apps in their own windows" removed on Mac and Fedora with `launchable_apps` / `open_app` (D4 says all remote control goes, and an app window you can't touch is useless); Mac and Fedora mirror windows lose mouse, scroll, keyboard and nav buttons; phone drops `SYSTEM_ALERT_WINDOW` and its Setup row, links and Wi-Fi mirror consent always use a notification; USB pairing now resets the overlay app-op to `default` instead of granting it; docs updated. | `cargo test -p droiddeck-core --locked`; Mac Release build; APK build; Fedora `cargo check --workspace --all-targets` in fedora-builder:45; grep finds no `InputEvent`, `control=true`, `SYSTEM_ALERT_WINDOW allow` | Remove remote control: mirroring is view only | Mirroring not yet re-tried on the phone; Hardus to confirm the banking app; `appops get za.co.hbit.droiddeck SYSTEM_ALERT_WINDOW` shows `default` after the next USB pairing. |
| 2026-12-04 | Claude (fix session, 2026-12-03 audit P2) | L1, L3, L4, L13, M3, M4, M6, M9, A13, F1, F2; WP1 items 1–4, 6–11 | See the 2026-12-03 audit's Fix notes (P2). | `cargo test -p droiddeck-core --locked`; Mac and APK builds; Fedora `cargo check` in fedora-builder:45 | Clipboard sync that just works: text only, one push per phone, helper supervisor, GNOME extension | Real-phone checks of WP1's done-list; F1 on the laptop by Hardus. |
| 2026-12-04 | Claude (fix session, P4 of the 2026-12-03 fix list) | C1, C2, C3, C11, C12, C13, C14 | **C1:** `files::is_protected_root` / `is_same_or_ancestor` / `check_move` used by adb rename, move_replace, copy, delete, `MemFs`, WebDAV MOVE/COPY (403) and the phone's `FileOps`; `move_replace` never `rm -rf`s first (file over file: `mv -f`; otherwise move aside, move, then remove); case-only renames go through a temporary name. **C2:** adb uploads go to `.<name>.droiddeck-part`, byte count checked, then `mv -f`; part removed on error; new files the queue knows are new are written directly and removed on failure; the phone's bulk write replaces with an atomic move instead of delete + rename. **C3:** the WebDAV GET channel carries data / end / error, a failed or short phone read cuts the connection; 416 for unsatisfiable ranges. **C11:** FUSE streams the save from the cache file and clears `dirty` only after the upload worked. **C12:** FUSE `rmdir` uses a real `rmdir` (ENOTEMPTY). **C13:** pulls never overwrite: conflict policy, default Keep both. **C14:** edit in place advances its marker only after a successful save and retries with 2–60 s backoff. | `cargo test -p droiddeck-core --locked` (new: `move_guards`, `push_conflict_policies`, `pull_keeps_both_and_dates`, `retry_continues_where_it_stopped`, `junk_is_skipped`, WebDAV `short_reads_are_errors`); Mac Release build; APK build; Fedora `cargo check --workspace --all-targets` in fedora-builder:45. On the S25 over Wi-Fi adb with `droiddeck-cli` (old build = commit 77d2d4f): push 1,000 × 100 KB 67.9 s → 13.8 s, pull 77.2 s → 8.8 s (one 100 MB file: 9.6 s); all 1,000 files arrived, checksums match, phone dates kept on pull, no part files left. | Safe, fast copying: conflict prompt, resume, dates, pipelined adb transfers | C4–C10, C15–C17 and the rest of WP3 are still open. |
| 2026-12-04 | Claude (fix session, old work packages) | C4, C7, C9, C10, C15, C16, C20, C23, L7, L9, L10, L11, L12; C5, C18, C24, C26, L2, L6, L8 partly | Core part of WP2, WP3 leftovers, WP4 and WP5: WebDAV dot segments and Host/Origin checks, 12 workers, all woken on stop; synthetic device rows kept; sync trash skipped and time-stamped, import keeps desktop edits, missing roots are errors, in-sync snapshot saved, numbered conflict copies, part cleanup, phone dates, auto-sync errors logged, pairs follow the phone id; MTP send-before-delete and unnamed temp file; adb timeouts and command deadlines, adb stopped before joins; device lengths capped; private data folder and leftovers removed, thumbs capped; link ping on reconnect, slot guarded against stale close handlers, negative device-id cache, reinstall detection and `error_kind`; identity never silently regenerated; `droiddeck.log`; pairing attempts in parallel and QR removed. | `cargo test -p droiddeck-core --locked` (71 unit, 4 + 6 + 1 integration, new tests for C4, C5, C7, C9/C10); Mac build and Fedora check after the merge; RPM via `scripts/release-linux.sh`. Not tried on the phone. | Core: WebDAV, sync, MTP, adb timeouts, link robustness, private data folder, log file | C5 path prefix, C6 serial check, C19, C22, C24 rest, C25, C26 rest, C27 (fusefs/mtp tests), L5, L8 threads, L14. |
| 2026-12-04 | Claude (subagent, Android; merged by the fix session) | A1, A2, A4, A6, A7, A9, A15, A16, A18, A20, A21, A22, A23; A5, A8 already; A12, A14, A17 partly | Phone app: key safety and warnings, pairing host checks, drop sockets on remove, robust service and handlers, worker pool, boot handling, NSD re-registration, handshake limits, data-extraction rules, strings, minSdk 33, Gradle version check, synchronised device id; also the phone half of A3 (no link service outside the main user). | `scripts/build-apk.sh` (signed release, versionCode from commit count); manifest checked with aapt2. Not run on the phone. | Phone app: fix the open A findings of the 2026-11-22 audit | Real-phone checks (upgrade keeps pairings, USB pairing, remove drops link, NSD after network change, mirroring, boot, find-phone, update). |
| 2026-12-04 | Claude (fix session; docs by a subagent) | B1, B2, B5, B6, B7, B9, B11, B12; B3, B10 partly; D3 applied | WP9: `release-linux.sh` lock, newer-RPM guard, fetch-before-build, dirty-path warning, HEAD re-check, push-failure message, `--locked`, nullglob; new `scripts/release-android.sh` and `scripts/release-mac.sh`; platform-tools pinned and checksummed; RPM ships only adb; Gradle checksum; notices; docs drift fixed. | `bash -n` on the scripts; RPM built with the new script by `scripts/release-linux.sh`; APK build after the checksum. The Android and Mac release scripts have not been run yet (releases on request). | Release scripts, pinned platform-tools, docs | B8, B10 container pinning, D3 long term. |
| 2026-12-04 | Claude (subagent, Mac; merged by the fix session) | M1, M2, M5, M8, M10, M11, M12, M13, M14, M15, M16, M18, M19, M21, M23, M24, M25, M27, M28; M22 partly; M17 won't fix | Errors become notifications when the window is hidden; wake reconnect and battery refresh off the main thread; link state, error and Pair again on the device card; Unpair confirms and tells the phone; pulled files quarantined and apps/scripts ask before opening; ejected mount remounted; mirror start generation; selection keyed by phone id; bounded thumbnail queue; edit sessions listed; stale listings ignored; Mac strings in i18n with Afrikaans; hotkey failures reported; spinner onError; language not rewritten; single Window scene; APK installs confirmed. Merge kept route display, folder APK install, PH5 "Already there", MI2/MI4. | Mac Release build succeeded after the merge; `gen-mac-strings.py` (334 strings). Not tried with the phone. | Merge Mac agent branch: open M findings of the 2026-11-22 audit | M20, M29, M30; M22 hardened runtime. |
| 2026-12-04 | Claude (subagent, Fedora; merged by the fix session) | F3, F4, F5, F7, F8, F9, F10, F12, F14, F15, F17, F18, F19, F20, F21, F22, F23, F24, F25; F13 partly; F16 won't fix | file:// URI for Open in Files; open-with and APK drops ask first; bounded thumbnail queue; mirror and webcam stop events, bus errors and start generation; SIGTERM/SIGHUP shutdown and stale-mount sweep; blocking calls off the GTK thread; sync pair list refresh and checks; System language; listing counter and rename checks; per-phone lists and device picker; quality by connection; private webcam recording file; mount only for Files, unmount after unplug, bookmarks removed; spec recommends GStreamer plugins; `set -f`; Contacts page, Reconnect now, about 160 strings with Afrikaans. Merge kept route display, PH5, ST1, diagnostics stamp, build version; 13 clashing i18n keys renamed `*_text` for the Fedora side. | `cargo test -p droiddeck-core --locked` (71 unit + integration); `fbuild cargo check --workspace --all-targets --locked`; Mac Release build; RPM via `scripts/release-linux.sh`. Not tried on the laptop. | Merge Fedora fixes for the open F findings of the 2026-11-22 audit | F13 error_kind display; webcam rotation restart needs a real test; state and transport labels English only. |
