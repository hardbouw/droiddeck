# DroidDeck full audit and fix list — 2026-12-03

Audit only: no code was changed. This file is the audit record and the fix list to hand to the
agent that does the fixes. Start at [Part 4](#part-4--fix-list) if you are that agent.

- **Asked by:** Hardus, 3 Dec 2026: "audit the app and make a fix list of all the bugs and gaps".
  He named four things: the phone's file list in DroidDeck can't be sorted; there is no search;
  file copying is a major part and needs to be better; remove notifications, they bother him.
  Focus on clipboard sync and the file manager, but check every other feature too.
- **Relation to the 2026-11-22 audit** ([full-app-audit-2026-11-22.md](full-app-audit-2026-11-22.md)):
  almost none of its fixes have been made. Since then only the phone-install line (A3/B4) and the
  adb-trace cleanup (C19 data part) are done, plus Mac signing decided (D5) but not built. Its
  findings are still open and are **not repeated here**; this file lists what is new and then
  one fix list that pulls in the old ids where they belong.
- **Scope:** tree at `eb75e8a` (clean). Rust core, Mac app, Fedora app, Android app and helper.
- **Method:** Claude (Opus 5.5) read the file manager, transfer, clipboard and notification code
  on all four sides (core, Mac, Fedora, phone and helper). Two sub-reviewers read the other
  features (devices, pairing, settings and shells; photos, apps, contacts, mirroring, webcam,
  speed test, folder sync) with the old audit in hand so they only report new things. Every High
  and Medium bug was checked against the source by the lead reviewer; the gaps (missing features)
  in Part 3 come from the sub-reviews with spot checks only.
- **What was run:** `cargo test -p droiddeck-core --locked`: 66 tests pass.
- **What was not run:** no app was built or driven, nothing was tested on the phone, the Mac or
  Fedora. Findings that depend on runtime behaviour are marked **NV** (needs verification).

## Summary

| Area | High | Medium | Low |
| --- | --- | --- | --- |
| FM: Files tab (browse, sort, search) | 2 | 6 | 3 |
| FT: File copying and transfers | 2 | 6 | 2 |
| CB: Clipboard sync | 1 | 5 | 4 |
| NT: Notifications (removal request) | — | — | — |
| DV: Devices, link, shells, phone screens | 0 | 7 | 21 |
| AP: Apps manager | 1 | 2 | 2 |
| PH: Photos and gallery | 0 | 5 | 6 |
| SY: Folder sync and auto-import | 0 | 4 | 1 |
| MI: Mirroring and webcam | 0 | 3 | 3 |
| CT: Contacts | 0 | 1 | 2 |
| ST: Speed test | 0 | 0 | 3 |

Counts include gaps (missing features) as well as bugs.

What Hardus will notice most, in order:

1. **CB1** Copying the same text again after something else is silently ignored, in both
   directions. Clipboard sync looks random.
2. **M4** (old, still open) After each clip arrives from the phone, the Mac swallows your next
   copy: it is never sent to the phone.
3. **L1** (old, still open) "Pull clipboard" cannot work when the phone is on Wi-Fi without adb.
4. **FM1 / FM2** The Files tab cannot sort and cannot search, on Mac or Fedora.
5. **FT1** Copies in both directions replace existing files without asking.
6. **FT2** After unplugging USB, queued copies and every Retry go to the dead USB route and fail.
7. **FT4** Files copied to the computer lose their dates, so photos all show today.
8. **C1 / C2 / C3** (old, still open) the data-loss bugs in move/copy/upload/download.
9. **AP1** Uninstalling an app from DroidDeck also removes the Dual Messenger copy and its data.
10. **NT1** Notification mirroring is on with no off switch; it is to be removed (decision D6).

---

## Part 1 — What Hardus reported

**R1. The file list can't be sorted.** Confirmed. Mac: `mac/DroidDeck/Views/FilesView.swift:27`
builds the `Table` without a `sortOrder` binding or comparators, so clicking a column header does
nothing. Fedora: the Files page is a plain `gtk::ListBox` of rows with no column headers at all
(`linux/src/pages.rs:599-602`, `:736-747`). Both show exactly the order the core returns: folders
first, then name, case-insensitive and not natural, so `IMG_10` comes before `IMG_9`
(`core/src/files.rs:104`; the link path does the same in `core/src/link/fs.rs`, `list()`).
→ FM1.

**R2. No search.** Confirmed. Neither app has a filter box in Files, the core has no search call,
and the link protocol has no search operation (`proto/droiddeck.proto`, `FileRequest.Op`). The
only workaround is Finder or Nautilus on the mounted phone, which searches by listing every folder
over WebDAV or FUSE and is very slow. → FM2.

**R3. File copying needs to be better.** Ten new findings (FT1–FT10), plus the old data-loss
findings C1, C2, C3, C11–C14, which are in the same code and still open. → Part 4, P4.

**R4. Remove notifications.** Mapped in NT1. Phone-notification mirroring shares the phone's
notification-listener permission with call alerts and Now Playing, so Hardus has to say how much
goes (decision D6).

---

## Part 2 — Findings

Severity: **High** = data loss, or a main feature that does not work as a user expects.
**Medium** = a real bug or a gap with a narrower trigger. **Low** = small or cosmetic.
**NV** = needs verification on a device. All findings are **open**. Paths are relative to the repo
root; Android Kotlin files are under `android/app/src/main/java/za/co/hbit/droiddeck/`.

### FM — Files tab (in-app browser, Mac and Fedora)

**FM1 · High · No sorting** (Mac, Fedora) — **Fixed** (2026-12-04)
- Where: `mac/DroidDeck/Views/FilesView.swift:27-37`; `linux/src/pages.rs:599-602`, `:736-747`; `core/src/files.rs:104`.
- Problem: see R1.
- Fix: Mac: `Table(of:selection:sortOrder:)` with `KeyPathComparator`s for Name (Finder-style
  natural order, `localizedStandardCompare`), Size, Modified and Kind, plus a "Folders first"
  option; remember the choice in `UserDefaults`. Fedora: replace the `ListBox` with a
  `gtk::ColumnView` (Name, Size, Modified, Type) with sorters, or at least a sort drop-down;
  remember the choice in core settings. Core: make the default order natural.

**FM2 · High · No search or filter** (Mac, Fedora, core, phone) — **Fixed** (2026-12-04)
- Where: `FilesView.swift` (no filter); `linux/src/pages.rs:578-670` (no filter); `core/src/files.rs` (`PhoneFs` has no search); `proto/droiddeck.proto` (`FileRequest.Op` stops at `VOLUMES = 8`).
- Problem: see R2. With 10,000 files in `DCIM/Camera` there is no way to find one.
- Fix, two parts:
  1. **Filter this folder** as you type: Mac `.searchable` on the Files view, Fedora a
     `gtk::SearchEntry` in the toolbar; matches names in the loaded list, no phone round trip.
  2. **Search the phone** (recursive): add `search(serial, root, query, limit)` to the core,
     returning entries with their full path. Over adb run
     `find <root> -iname '*<q>*' -exec stat -c '%s|%Y|%F|%n' {} +` (toybox `find` and `stat`;
     check on the S25, NV), skipping `Android/data` and `Android/obb`. Over the link add
     `FileRequest.Op.SEARCH = 9` (phone walks with `File.walk`, cap and cancel). Show results in
     the same table with a Path column and "Show in folder". Cap at 2,000 results with a
     "Show more" row; cancel when the query changes.

**FM3 · Medium · Hidden files can never be shown** (Mac, Fedora) — **Fixed** (2026-12-04)
- Where: `FilesView.swift:147` reads `UserDefaults` `showHidden`, but nothing sets it; `linux/src/pages.rs:744` always drops names starting with `.`.
- Fix: a "Show hidden files" toggle in the Files toolbar (and View menu on Mac, ⌘⇧.).

**FM4 · Medium · Fedora: one file at a time** — **Fixed** (2026-12-04)
- Where: `linux/src/pages.rs:601` (`SelectionMode::None`), row menus `:770-797`, `download()` `:843-858`.
- Problem: every action is in a per-row menu. Downloading 50 photos means 50 folder dialogs;
  there is no select-all, no multi-delete, no Download button in the toolbar.
- Fix: multiple selection with an action bar (Download, Delete, Copy, Move) and Ctrl+A.

**FM5 · Medium · No move or copy between folders on the phone** (Mac, Fedora) — **Fixed** (2026-12-04)
- Where: Mac context menu `FilesView.swift:186-210`; Fedora row menu `linux/src/pages.rs:770-797`; core already has `copy` and `rename` (`core/src/ffi.rs:1023-1030`).
- Problem: only Rename (same folder) and Duplicate exist. To move a file to another folder you
  must download it, delete it and upload it again.
- Fix: Cut / Copy / Paste inside the phone (⌘X ⌘C ⌘V on Mac), "Move to…" and "Copy to…" with
  a folder picker, and dragging rows onto a folder row. Run them as transfer jobs (FT6).

**FM6 · Medium · Drops always land in the folder being shown** (Mac, Fedora) — **Fixed** (2026-12-04)
- Where: `FilesView.swift:53-56` (drop target is the whole table); `linux/src/pages.rs:664-672`.
- Problem: dropping files from Finder or Nautilus onto a folder row puts them next to that folder.
- Fix: folder rows are their own drop targets; highlight the row under the pointer.

**FM7 · Medium · Opening any file starts an edit session and shows no progress** (Mac, Fedora) — **Fixed** (2026-12-04)
- Where: double-click → `edit()` `FilesView.swift:167-185`, Fedora `linux/src/pages.rs:762-768`, `:833-841`; `core/src/ffi.rs:1106` (`edit_in_place` pulls the whole file before returning).
- Problem: double-clicking a 2 GB video blocks for minutes with no progress bar and no cancel;
  it looks like nothing happened. Every opened photo also starts a watcher thread for 12 hours
  that uploads the file back if anything touches it.
- Fix: "Open" pulls a read-only copy through the transfer queue (progress, cancel), then opens it;
  "Edit" stays an explicit menu item. On Mac add Quick Look (space bar).

**FM8 · Medium · Re-opening a file that is being edited shows the old copy and can overwrite newer phone changes** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:1099-1101`.
- Problem: when an edit session exists, `edit_in_place` returns the old local copy without
  checking whether the phone file changed since; the next save replaces the phone's newer version.
- Fix: compare the phone's size and mtime with what was pulled; if it changed, ask "The phone has
  a newer version: open that / keep mine".

**FM9 · Low · Navigation basics are missing** (Mac, Fedora) — **Fixed** (2026-12-04)
- Where: `FilesView.swift:84-100`, `:153` (`selection.removeAll()` on every reload); `linux/src/pages.rs:599-640`.
- Problem: no back/forward, no clickable breadcrumb and no way to type a path, no keyboard
  shortcuts (⌫ delete, Return rename, ⌘↑ up, ⌘⇧N new folder), selection and scroll position are
  lost on every refresh, going up does not select the folder you came from.
- Fix: history stack, breadcrumb path bar that accepts a typed path, shortcuts, keep selection.

**FM10 · Low · The view says little about what is on the phone** (Mac, Fedora) — **Fixed** (2026-12-04), thumbnails still open
- Where: `core/src/device.rs:255-262` (`total_bytes`, `free_bytes` unused by Files); `linux/src/pages.rs:756` (one generic icon for every file).
- Fix: a status line "N items · X selected (size) · Y GB free"; type icons on Fedora; thumbnails
  for photos and videos later (the photos module already makes them).

**FM11 · Low · New files don't appear after a copy finishes** (Mac, Fedora) — **Fixed** (2026-12-04)
- Where: `FilesView.swift:283-288` (reload after a fixed 1.5 s); `linux/src/pages.rs:680-696` (2 s).
- Problem: a large upload is still running at that moment, and nothing reloads when it finishes.
- Fix: reload when a transfer into the folder being shown reaches Done.

### FT — File copying and transfers

**FT1 · High · Copies replace existing files without asking, both ways** — **Fixed** (2026-12-04)
- Where: push `core/src/transfers.rs:331` (writes straight to the target path); pull `:395` (renames over an existing file); phone side `LinkService.kt` `bulk()` deletes the old file before renaming the part file.
- Problem: copying `report.pdf` to a phone folder that already has a different `report.pdf`
  replaces it with no prompt; the same when copying to the Mac. Old C2 (in-place upload) and C13
  (pull) cover the mechanics; this is the missing user choice.
- Fix: a conflict policy per job: **Ask** for manual copies (Replace / Skip / Keep both, with
  "Do this for all"), **Skip if identical** (same size and mtime) for imports and sync. Keep both
  uses `copy_name` (`core/src/files.rs:70`).

**FT2 · High · After a USB ↔ Wi-Fi switch, queued copies and every Retry fail** — **Fixed** (2026-12-04)
- Where: `core/src/transfers.rs:166-175` (retry reuses `job.fs`); `core/src/ffi.rs:1036-1045` (`push`/`pull` bind the job to the route chosen at queue time).
- Problem: a job holds the `AdbFs` for the USB serial. Unplug the cable during a big copy: the
  running file fails, every queued job then fails on the dead serial, and Retry fails again
  forever, even though the phone is still reachable over Wi-Fi adb or the link.
- Fix: store the phone id (or the stable serial) in the job and resolve the filesystem with
  `inner.fs(best route)` when the job starts and on retry. If the route drops mid-file, wait up to
  30 s for another route and continue from that file.

**FT3 · Medium · Retry starts a whole folder again** — **Fixed** (2026-12-04)
- Where: `core/src/transfers.rs:166-175`, `:341-370`.
- Problem: retrying a 3,000-photo folder that failed at photo 2,900 copies all 3,000 again (and
  with FT1's Replace, overwrites the ones already there).
- Fix: track completed files in the job; Retry continues with the failed file. Clean the
  `.droiddeck-part` left by the failed one.

**FT4 · Medium · Files copied to the computer lose their dates** — **Fixed** (2026-12-04)
- Where: `core/src/transfers.rs:341-400` (no mtime set after `rename`); phone-side copy `core/src/files.rs:145` (`cp -r`) and `LinkService.kt` `FileOps` COPY (`copyRecursively`).
- Problem: every pulled photo shows today's date in Finder or Nautilus, so sorting by date is
  useless. Duplicates on the phone also get new dates. (Pushes do keep the date.)
- Fix: `File::set_modified(phone mtime)` after the rename (also for folder entries); `cp -rp` on
  the phone; set `lastModified` per file in `FileOps` COPY.

**FT5 · Medium · Folders with many small files copy slowly (NV on real numbers)** — **Fixed** (2026-12-04)
- Where: `core/src/adb/mod.rs:110-113` and `:209-210` (`features` host query on every sync session, not cached); `core/src/files.rs` `AdbFs::read_to` / `write_from` (new connection per file); `RemoteFs::list` (new connection per folder in `walk`); `core/src/transfers.rs:304-306` (one `mkdir -p` shell per folder); `core/src/link/fs.rs` `bulk()` (new TLS connection per file over Wi-Fi).
- Problem: per-file setup costs dominate for photo folders, music libraries and project folders.
- Fix: cache `features` per serial; reuse one sync session per job; one `mkdir -p` with all
  folders; over the link reuse a bulk connection for consecutive files or run 2–4 files at once.
  Measure before and after with 1,000 × 100 KB files over USB and Wi-Fi.

**FT6 · Medium · Copy, duplicate and delete on the phone have no progress and can time out** — **Partly fixed** (2026-12-04): no time-outs or stalled link; no progress yet
- Where: `core/src/files.rs:145` (`cp -r` in one blocking shell with no timeout, old C16); `core/src/link/fs.rs` `op()` (30 s request timeout) with the phone doing the work on the control thread (old A8).
- Problem: duplicating a large folder over Wi-Fi reports failure after 30 s while the phone keeps
  copying, and the link can drop because pings stop. Over USB the UI just waits with no feedback.
- Fix: run phone-side copy, move and recursive delete as transfer jobs (walk, then per file, with
  progress and cancel); over the link make long operations asynchronous (operation id plus
  progress messages) on a worker thread.

**FT7 · Medium · "Share to desktop" from the phone is invisible and can fail silently** — **Partly fixed** (2026-12-04): through the queue, outbox copy deleted; phone still copies to the outbox first
- Where: `Activities.kt:466-497` (`ShareActivity` copies the whole file to the outbox first); `core/src/ffi.rs:679-713` (`receive_offer` pulls outside the transfer queue, errors only logged at `:682-684`).
- Problem: sharing a 2 GB video copies 2 GB on the phone before anything starts; the desktop then
  pulls it with no progress and no cancel, and if it fails Hardus is never told and a
  `.droiddeck-part` file stays in `~/Downloads/DroidDeck`. It only works over the link: with the
  phone on USB adb but no link, sharing says "not connected". Outbox copies stay up to 24 h.
- Fix: queue received offers as Pull transfers (progress, cancel, error shown); read straight from
  the shared content URI over the bulk link instead of copying to the outbox, or delete the outbox
  copy once the desktop confirms; remove the part file on error.

**FT8 · Medium · "Send to phone" says files were saved even when they failed** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:1068-1088`.
- Problem: after waiting for the jobs it posts "N file(s) saved to Download/DroidDeck" on the
  phone whatever their state. The target folder is fixed.
- Fix: count Done jobs and report failures on both sides; let Settings choose the target folder.

**FT9 · Low · The transfer list lacks basics** (Mac, Fedora) — **Fixed** (2026-12-04)
- Where: `core/src/transfers.rs:31-45` (`TransferInfo`); Mac `mac/DroidDeck/Views/ManageViews.swift:92-185`; Fedora `linux/src/pages.rs:155-180`, `:1389-1434`; Mac download dialog `FilesView.swift:219-228`.
- Problem: folder jobs show no current file name and no time left; Retry leaves the failed row
  next to the new one; Fedora has no per-row Cancel, Retry or Show in folder (only "all" buttons)
  and rebuilds every row on each update (old F6); the activity log can't be searched or cleared;
  every Mac download asks for a folder.
- Fix: add `current_file` and `eta_secs` to `TransferInfo`; replace the retried row; per-row
  actions on Fedora; a default download folder in Settings with an "Ask every time" option.

**FT10 · Low · Folder uploads copy Mac and Windows junk** — **Fixed** (2026-12-04)
- Where: `core/src/transfers.rs:416-418` (only `.DS_Store` is skipped).
- Fix: also skip `._*`, `.Spotlight-V100`, `.Trashes`, `.fseventsd`, `Thumbs.db`, `desktop.ini`.

Old findings in the same code, still open: **C1** (move/copy can `rm -rf` a root), **C2** (uploads
overwrite in place), **C3** (failed read served as complete), C11, C12, C13, C14, C16, C25
(symlinks and FIFOs in folder pushes), M18, M19, M20, M29, F6, F15, A5, A8, A16.

### CB — Clipboard sync

**CB1 · High · Copying the same text again after something else is ignored, both ways** — **Fixed** (2026-12-04)
- Where: core `core/src/ffi.rs:527` (`last_desktop_clip`) and `:1273` (`last_phone_clip`); helper `android/helper/src/za/co/hbit/droiddeck/helper/Main.java:110`, `:141` (`lastSetText`); phone app `LinkService.kt:285-288` and `DroidDeckApp.kt:59` (`lastFromDesktop`).
- Problem: each echo guard remembers the last text that came from the other side **forever**.
  - Copy "A" on the Mac → the phone gets A. Copy "B" on the phone → the Mac gets B. Copy "A" on
    the phone again → the Mac never gets it and still has B.
  - Copy "B" on the phone → the Mac gets B. Copy "C" on the Mac → sent. Copy "B" on the Mac
    again → not sent; the phone keeps C.
  The same happens with the phone's "Send clipboard" button (the old A13 is one case of this).
- Fix: a guard should only drop the first report of the text we just wrote, within about 5 s.
  Clear `last_desktop_clip` when the phone reports any other text and `last_phone_clip` when the
  desktop does; the helper clears `lastSetText` once it has seen a different clip; the phone app
  clears `lastFromDesktop` the same way. Add core unit tests for both sequences above.

**CB2 · Medium · Each desktop copy is written to the phone two or three times** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:727-729` (`connected_serials` returns every route), `:1280-1284`; `core/src/clipboard.rs:149-152` (`set_text` starts a helper if none runs).
- Problem: the tracker snapshot lists the USB serial, the hidden Wi-Fi adb serial and the `link:`
  row of the same phone, and the clip is pushed to each. On the hidden Wi-Fi route `set_text`
  restarts the helper that `on_devices` just stopped (`ffi.rs:419-425`), so two helpers then watch
  one phone and every phone copy is reported twice. Whether Samsung shows a "Copied" pop-up per
  write is NV.
- Fix: push once per phone, to the best route from the merged list; never start a helper on a
  route listed in another device's `other_routes`.

**CB3 · Medium · Nothing restarts the clipboard helper when it stops** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:436-446` (started only when a device becomes ready); `core/src/clipboard.rs:127-129` (the reader thread just logs "stopped").
- Problem: if the helper process exits (Wi-Fi blip on Wi-Fi adb, phone kills it, adbd restart),
  phone → desktop sync stops silently until the phone disconnects and reconnects. Nothing on screen
  says sync is off.
- Fix: a supervisor in the core that, every 5 s while auto-sync is on, makes sure a helper runs on
  each ready phone's best adb route; show "Clipboard: syncing / not syncing (reason)" on the device
  card. This is WP1 item 2 of the old audit, made concrete.

**CB4 · Medium · Mac: every copy wipes the clipboard history search** — **Fixed** (2026-12-04)
- Where: `mac/DroidDeck/AppModel.swift:266`, `:278` (`reloadClips()` with an empty query), `:201` (new clips inserted whatever the filter).
- Problem: while you search history, any copy on the Mac (or a clip from the phone) refills the
  list with everything; the search box still shows your text.
- Fix: keep the query in `AppModel` and always reload with it; skip non-matching inserts.

**CB5 · Medium · Fedora: no background clipboard sync on GNOME Wayland (old F1, now with a fix)** — **Fixed** (2026-12-04) (in code; Hardus to test on the laptop)
- Where: `linux/src/main.rs:164-178` (sync only on window focus), `:251-264`.
- Problem: on Wayland only the focused app can read or set the clipboard, so a copy on the laptop
  reaches the phone only when the DroidDeck window is focused. `wl-paste --watch` needs the
  data-control protocol, which GNOME does not offer.
- Fix: ship a small GNOME Shell extension in the RPM (as clipboard managers do) that listens to
  `Meta.Selection` owner changes and talks to DroidDeck over D-Bus: it reports new desktop text and
  sets text arriving from the phone. Keep focus sync as the fallback when the extension is off.

**CB6 · Medium · Phone: sending text needs the clipboard, which Android blocks** — **Fixed** (2026-12-04) (gap)
- Where: `AndroidManifest.xml:78-100` (share target and `ClipboardActivity` only).
- Problem: without adb, the only ways are the tile or the app, which read the clipboard while
  focused. Selected text can't be sent directly.
- Fix: add a `PROCESS_TEXT` activity, "Send to desktop", to Android's text-selection menu. It gets
  the selected text from the system and needs no clipboard read.

**CB7 · Low · Mac: opening the Clipboard tab rewrites the auto-sync setting** — **Fixed** (2026-12-04)
- Where: `mac/DroidDeck/Views/ClipboardView.swift:6`, `:16`, `:57-60`.
- Problem: `auto` starts as `true`; `onAppear` sets the stored value, which fires `onChange` and
  calls `setClipAutoSync` on the main thread, starting or stopping helpers over adb each time the
  tab opens. Same pattern as old M25.
- Fix: load the value before attaching `onChange`; call through `model.run`.

**CB8 · Low · Copying an old entry from history adds a duplicate and re-sends it** — **Fixed** (2026-12-04)
- Where: `ClipboardView.swift:63-72` (`copy` writes the pasteboard), then `AppModel.swift:259-267`.
- Fix: when copying from history, move the existing row to the top instead of adding a new one;
  show whether each desktop entry reached the phone.

**CB9 · Low · Copying files in Finder sends their names to the phone** — **Fixed** (2026-12-04)
- Where: `mac/DroidDeck/AppModel.swift:259-266` (any pasteboard with a string is sent).
- Problem: Finder puts the file name on the pasteboard as text, so the phone clipboard fills with
  file names.
- Fix: skip pasteboards that hold file URLs (along with the concealed types of old M9). Later
  option: "copy files on the Mac, paste on the phone" by sending them to Download/DroidDeck.

**CB10 · Low · Fedora puts phone images on the clipboard even with auto-sync off** — **Fixed** (2026-12-04)
- Where: `linux/src/main.rs:257-261`.
- Fix: moot once image clips are removed (decision D1, old WP1 item 3); remove this branch then.

Old clipboard findings, still open and needed for sync to feel reliable: **M4** (the Mac drops the
next copy after every received clip; `AppModel.swift:204`, `:211`, `:263` unchanged), **L1** (pull
has no link path), **L3**, **L4**, **M3**, M6, M9, A13, F2 and the rest of WP1 (helper over Wi-Fi
and Tailscale adb, text only).

### NT — Notifications

**NT1 · Request · Remove notification mirroring** — **Fixed** (2026-12-04, D6 b: call alerts and Now Playing went too)
- Problem: every phone notification pops up on the Mac and Fedora. There is no master switch, only
  per-app filters (`core/src/db.rs:335-365`); the only setting is `notif_history`.
- What it touches:
  - **Phone:** `NotificationService.kt` forwards every notification (`onNotificationPosted`,
    `onNotificationRemoved`, `resendAll`, `performAction`); `LinkService.kt:203`, `:219`, `:264`;
    the "Notification access" row on the Permissions screen (`Activities.kt:145-149`, `:285-288`).
  - **Protocol:** `Notification`, `NotificationRemoved`, `NotificationAction` (Envelope tags
    21–23, `proto/droiddeck.proto:87-117`); mark the tags `reserved`.
  - **Core:** the `Body::Notification` handling in `on_link_message` (`core/src/ffi.rs`), the
    `notifications` and `notif_filters` tables and their functions (`core/src/db.rs:109-125`,
    `:301-365`), the `notification_posted` / `notification_removed` callbacks and the history,
    filter, action, reply and dismiss exports.
  - **Mac:** `Views/NotificationsView.swift` (whole tab, which also hosts Now Playing at line 12),
    the phone-notification parts of `Notifier.swift` (`show`, `remove`, `category`, reply and
    action handling), `AppModel.posted` / `removed` (`AppModel.swift:214-224`), the nav entry
    (`Views/ContentView.swift:22`, `:125`), strings.
  - **Fedora:** `linux/src/main.rs:266-290` (gio notifications), the `show-notifications`,
    `notif-action` and `notif-dismiss` actions (`:350-380`), the Notifications page
    (`linux/src/pages.rs:245-325`, `:1205-1247`), the nav entry (`main.rs:474`).
  - **Docs:** README feature list, `docs/PLAN.md`, `docs/INSTALL.md`.
- What it shares with features that could stay:
  - **Call alerts** (answer, decline, silence) and **Now Playing / media controls** come from the
    same phone `NotificationListenerService` and need its permission.
  - DroidDeck's own pop-ups: "Received from <phone>" on the desktops (`AppModel.swift:245-248`,
    `linux/src/main.rs:316-321`), "Received from desktop" on the phone (`core/src/ffi.rs:1080`),
    and the phone's ongoing service notification (Android requires that one while the service
    runs; it is already the quietest level).
- Fix: after D6. Whatever is chosen, move Now Playing to the device card before deleting the tab.

---

## Part 3 — Other features

From the two sub-reviews, with the High and Medium items re-checked against the source. Two
reports duplicated Part 2 (pulled files get today's date = FT4; jobs stick to a dead route =
FT2, which also hits photo import, `core/src/ffi.rs:1341-1345`) and were merged there.

### DV — Devices, connection, link, desktop shells, phone app screens

**DV1 · Medium · A working direct Wi-Fi link is torn down and rebuilt through the Wi-Fi or Tailscale adb tunnel** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:917-930` (the link manager gets each phone's best adb route, Wi-Fi and Tailscale adb included); `core/src/link/manager.rs:248-255` (`usb_serial_for` matches any adb route); `:195-206` (a live link is closed whenever `best != s.route`); `:220-225` (`last_host` saved only for direct links).
- Problem: unplug USB → the link reconnects directly; seconds later `wifi_reconnect_loop` brings
  Wi-Fi adb up and the next tick closes the healthy link and reopens it through `adb forward` over
  Wi-Fi adb. A second drop after every unplug, requests in flight fail, and from then on the link
  dies with every adb TCP hiccup. `last_host` goes stale (makes old L5 worse).
- Fix: move a live direct link only when the new best route is USB; use Wi-Fi or Tailscale adb
  tunnels only when no direct link connects.

**DV2 · Medium · A link over Wi-Fi or Tailscale adb is shown as "USB · 127.0.0.1:47xxx"**
- **Fixed** (2026-12-04): `LinkStatus.route` names the route ("USB", "Wi-Fi adb 192.168.0.27", "Tailscale adb 100.x", "Wi-Fi 192.168.0.27", "Tailscale 100.x"); shown on both desktops, in the speed test and diagnostics.
- Where: `core/src/link/manager.rs:260-264` (every tunnel candidate is `via_usb = true`); `core/src/ffi.rs:581`; `mac/DroidDeck/Views/SettingsView.swift:48`; `linux/src/pages.rs:1722`; diagnostics `core/src/ffi.rs:1988`.
- Problem: the troubleshooting screen names the wrong route.
- Fix: store the real route (USB, Wi-Fi adb, Tailscale adb, direct) and the phone's address in
  `LinkConn` and show those.

**DV3 · Medium · Fedora never shows why a link is down**
- **Fixed** (2026-12-04): Fedora shows "not connected: <last error>".
- Where: `linux/src/pages.rs:1719-1723` (no `last_error`; the Mac shows it, `SettingsView.swift:48`).
- Fix: show `last_error` when not connected.

**DV4 · Medium · Actions that start DroidDeck are dropped (timing NV)** — **Fixed** (2026-12-04)
- Where: Mac `AppModel.swift:111-117` (core starts asynchronously), `DroidDeckApp.swift:68-84` (Open With, Services); Fedora `linux/src/main.rs:653-678` (command line handled at once), `:180-186`, `:113-119` (no window, so no toast).
- Problem: when DroidDeck is not running, Nautilus "Send to phone", `droiddeck --send`,
  `--push-clipboard`, `--pull-clipboard`, Finder Open With and the Mac Service run before any
  phone is known and fail with "no devices": invisibly on Fedora, as a short toast on the Mac.
  With no start at login (DV19), the first use after each login fails.
- Fix: hold such actions until the first ready phone appears (up to about 5 s); on failure show
  the window or a system notification.

**DV5 · Medium · Stored Wi-Fi adb addresses are replaced on every USB plug-in** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:470-474` (`wifi_addrs.<id>` overwritten), `:428-433` (learned only over USB).
- Problem: plug in at the office, or with the phone's Tailscale off, and the home LAN or 100.x
  address is forgotten; away from home Wi-Fi adb (and so the D1 clipboard helper) can't reconnect
  until the next plug-in. A DHCP change at home has the same effect.
- Fix: merge addresses (keep the last few, never drop the Tailscale one); also learn them from the
  link (old L5).

| ID | Sev | Where | Problem | Fix |
| --- | --- | --- | --- | --- |
| DV6 | Low | `core/src/ffi.rs:1535-1549` | "Reconnect now" ignores `wifi_addrs.*` and says "No wireless phones found" while the background loop would connect | Share the loop's probing; reset its timer **Fixed (2026-12-04):** Reconnect now also probes the learnt `wifi_addrs` (shared `probe_wifi`). |
| DV7 | Low (NV) | `NotificationService.kt:209-219` | Now Playing never clears after the music app closes; Play/Next stay in the menu bar | Send an empty `MediaState` when no session is left (matters if D6 keeps media) **Won't fix (2026-12-04): Now Playing was removed (D6 b)** |
| DV8 | Low | `core/src/tracker.rs:103-121`; `core/src/ffi.rs:494-503` | A Tailscale adb route ties with LAN, wins on sort order and is never upgraded back to LAN at home | Rank LAN above 100.64.0.0/10; probe LAN while on Tailscale |
| DV9 | Low | `core/src/tracker.rs:48` | A Wi-Fi row that goes offline says "unplug and plug in again" | Hint per transport **Fixed (2026-12-04):** Wi-Fi rows say the connection was lost and reconnects by itself. |
| DV10 | Low | `core/src/ffi.rs:581` vs `:593` | Link Connected and Disconnected events use different serials, so a link badge (WP2 item 9) would stick | Remember and reuse the Connected serial **Fixed (2026-12-04):** Disconnected reuses the serial Connected used (`link_serials`). |
| DV11 | Low | `core/src/link/manager.rs:216-244`, `:288-298` | No log line for link up, drop or failed connect; the Mac diagnostics hold no link history | `log::info` / `log::warn` when the state or error changes **Fixed (2026-12-04):** `log::info`/`log::warn` on link up, drop and a changed connect error. |
| DV12 | Low | `SelfUpdate.kt:100` | A failed phone update says "Uninstall DroidDeck first", which wipes every pairing | Reword: send a build signed with the same key; don't uninstall **Fixed (2026-12-04):** message says send a build signed with the same key; don't uninstall. |
| DV13 | Low | `Activities.kt:176-181` | Phone Home's "connected" status is a snapshot; it doesn't update while open | Refresh while visible **Fixed (2026-12-04):** connected status refreshes every 3 s while the screen is open. |
| DV14 | Low | `Activities.kt:205` | Removing a desktop on the phone is one tap, no confirmation | Confirm with the desktop's name **Fixed (2026-12-04):** confirmation dialog with the desktop's name. |
| DV15 | Low | `Activities.kt:145-169`, `:182-191` | The missing-permissions count double-counts and includes optional grants; after WP11 the red card stays for ever | Count required permissions only **Fixed (2026-12-04):** only required permissions (files, notifications, battery) count. |
| DV16 | Low (NV) | `NotificationsView.swift:120`, `:152`; `LinkService.kt:324-339` | The volume slider goes stale; the phone never reports hardware volume key changes | `.onChange` on the Mac; a volume receiver on the phone **Won't fix (2026-12-04): Now Playing was removed (D6 b)** |
| DV17 | Low | `linux/src/pages.rs:474-558` | The Fedora device dialog is a frozen snapshot and lacks Mirror and Volume | Update on `devices_changed`; add both |
| DV18 | Low | `core/src/ffi.rs:429`, `:491-493` | Turning off "Switch to Wi-Fi automatically" leaves existing Wi-Fi adb routes up | Disconnect the routes DroidDeck opened; say port 5555 stays open until reboot **Fixed (2026-12-04):** turning it off disconnects the Wi-Fi routes to learnt addresses; both apps say port 5555 stays open until the phone restarts. |

Gaps: **DV19 (Medium) — Fixed 2026-12-04** (Start at login on both desktops) no start at login on either desktop (nothing uses `SMAppService` or
`~/.config/autostart`), so after each login clipboard sync and the link are off until DroidDeck is
opened by hand: a Settings switch on both, starting hidden. **DV20 (Medium)** the Fedora app can't
say which build it is (`CARGO_PKG_VERSION` is always 0.1.0, `linux/src/pages.rs:1792`, `:1801`;
the RPM release isn't passed in, `scripts/build-rpm.sh:36`), and diagnostics leave out
`wifi_addrs`, the Wi-Fi fallback setting, standby routes, phone id and phone app version; Fedora
overwrites one fixed diagnostics file: build the release number in, show it in About,
`--version` and diagnostics. **Fixed** 2026-12-04: `build-rpm.sh` passes `DROIDDECK_RELEASE` (e.g. 0.1.0-52), shown in About, `--version` and diagnostics; diagnostics add the phone app version, route, Wi-Fi fallback, `wifi_addrs` and standby routes; Fedora writes a time-stamped file. **DV21 (Low)** Find phone works over the link only, has no Stop from
the desktop, and has no button on Fedora. **DV22 (Low)** volume can only be changed while something
plays. **Won't fix** 2026-12-04: the volume control went with Now Playing (D6). **DV23 (Low)** device cards don't say LAN or Tailscale or list standby routes. **DV24 (Low,
NV)** Pair is offered only on USB rows although `adb reverse` should work over Wi-Fi adb too.
**DV25 (Low)** the Mac doesn't show the phone app version (Fedora does) — **fixed** 2026-12-04. **DV26 (Low)** hotkeys
aren't shown in Settings or the menus; Fedora shortcut setup is in the docs only. **DV27 (Low)** a
downloaded phone update can't be retried once its notification is gone (`SelfUpdate.kt:159`,
`:206-209`). **DV28 (Low)** the Mac menu bar media block has no Previous or volume and shows any
phone's media.

Old findings that are worse than listed: **L5** (with Tailscale away from home the link can only
come through a Wi-Fi adb tunnel; DV1 keeps `last_host` stale), **L6** (Fedora never calls
`reconnect()`, even on resume), **C16** (one hung `adb shell` stops battery updates or link
reconnects for every phone, NV), **M7** (the same on Fedora), **M14** (the open Mac device sheet
shows "disconnected" after a USB → Wi-Fi switch, even after its own Wireless adb button), **F25**
(neither desktop has a link Reconnect button).

### AP — Apps manager

**AP1 · High · Uninstall removes the app for every user on the phone, including Dual Messenger (NV on Samsung)** — **Fixed** (2026-12-04)
- Where: `core/src/apps.rs:88-89` (`pm uninstall <pkg>`, no `--user`); install at `:78-80` already uses `--user current` for this reason; dialogs `mac/DroidDeck/Views/ManageViews.swift:59-62`, `linux/src/pages.rs:1314-1323`.
- Problem: without `--user`, `pm uninstall` removes the app for all users. Uninstalling WhatsApp
  from DroidDeck would also delete the Dual Messenger WhatsApp and its chats. The dialog shows
  only the package name.
- Fix: `pm uninstall --user current <pkg>`; show the app name in the dialog.

**AP2 · Medium · DroidDeck itself can be uninstalled from the Apps list** — **Fixed** (2026-12-04)
- Where: `core/src/ffi.rs:1370-1398` (`list_apps` has no filter; `launchable_apps` at `:1742` already hides `COMPANION_PACKAGE`).
- Problem: uninstalling it wipes the phone's key and every pairing, behind the same one-line
  confirmation.
- Fix: no Uninstall for the companion, or a second confirmation that says what it destroys.

**AP3 · Low · App actions on a Wi-Fi-only phone fail with an adb error**
- **Partly fixed** (2026-12-04): install, uninstall, backup and open use the best adb route and otherwise say "needs USB or wireless debugging" instead of an adb error. Buttons are still shown; no companion `ACTION_DELETE` yet.
- Where: `core/src/ffi.rs:1400-1408`, `:1438-1440` (Uninstall, Backup, Open need adb; `launch_app` doesn't call `best()`); buttons always shown (`ManageViews.swift:49-51`).
- Fix: disable with "needs USB or wireless debugging"; for Uninstall the companion can open the
  phone's own uninstall prompt (`ACTION_DELETE`).

Gaps: **AP4 (Medium)** split-APK backups (a folder of APKs, `core/src/apps.rs:111-120`) can't be
restored: Install takes one file; accept a folder and run `adb install-multiple -r --user current`. **Fixed** 2026-12-04 (Mac picker accepts a folder, Fedora has "Install split APK folder…").
**AP5 (Low)** Mac: no sort, size or install date (`AppInfo`, `core/src/apps.rs:9-19`), no spinner
during the up-to-60 s companion request, no refresh after Install. Fedora: no search, system apps
always hidden (`linux/src/pages.rs:1286`), no Open, no refresh after Uninstall (`:1322`), Backup
always to Downloads (`:1306`).

### PH — Photos and gallery

**PH1 · Medium · The gallery deletes a video over 2 GB right after downloading it**
- **Fixed** (2026-12-04): the pruner never removes the file just written or part files; neighbours are prefetched only for photos. Videos are still downloaded whole before playing (no streaming).
- Where: `core/src/photos.rs:113-122` (`prune_cache` after the rename), `:126-145` (oldest first, the new file included); neighbour prefetch `mac/DroidDeck/Views/PhotosView.swift:222-228`, `linux/src/pages.rs:1135-1141`.
- Problem: open a clip larger than 2 GB: it downloads, the pruner empties the cache and then
  deletes the new file, and the viewer gets a path that no longer exists (black player). Every
  reopen downloads it again. Opening a photo next to two long videos also starts two multi-GB
  downloads with no progress or cancel that keep running after the gallery closes.
- Fix: never prune the file just written or a part file; stream videos instead of caching them
  whole; prefetch only images.

**PH2 · Medium · Fedora Photos shows only the newest 600 items, silently**
- **Fixed** (2026-12-04): virtualised `gtk::GridView`, thumbnails load when tiles bind, count shown.
- Where: `linux/src/pages.rs:982` (`take(600)`).
- Problem: with 5,000 photos, older ones can't be seen or opened; "Import all" still imports all.
- Fix: a virtualised `gtk::GridView` that loads thumbnails when tiles are shown; show the count.

**PH3 · Medium · Thumbnails ignore EXIF orientation (NV)**
- **Fixed** (2026-12-04): decoder orientation applied, also to EXIF previews; new cache key (`o.jpg`). Not yet checked on the phone.
- Where: `core/src/photos.rs:94` (`image::load_from_memory`, which does not apply orientation).
- Problem: portrait photos stored with a rotation tag show sideways in the grid while the Mac
  viewer shows them upright.
- Fix: decode with `ImageReader`, apply `decoder.orientation()`, change the cache key so old
  thumbnails are rebuilt.

**PH4 · Low** Mac: "8 selected" counts selections in other albums but Import copies only the
current album's (`PhotosView.swift:21`, `:24`) — **fixed** 2026-12-04 (counts only what is shown). **PH5 · Low** Skipped imports show as
"Done · Zero KB" (`core/src/transfers.rs:362-370`); show "Already on computer" — **fixed** 2026-12-04 ("Already there · N skipped"). **PH6 · Low**
Photos is empty for an MTP device with no explanation (`core/src/photos.rs:20-25`, errors
swallowed at `:57-61`) — **fixed** 2026-12-04 (an error when no photo folder can be read). **PH7 · Low** Fedora gallery spins for ever after a failed download
(`linux/src/pages.rs:1097-1104`, `:1133`) — **fixed** 2026-12-04 (shows the error).

Gaps: **PH8 (Medium)** no video or HEIC thumbnails, and each thumbnail downloads the full original
(`core/src/photos.rs:79-90`; old M16, F5): ask the companion for MediaStore thumbnails
(`ContentResolver.loadThumbnail`), a few KB each, adb as fallback — **partly fixed** 2026-12-04: for JPEGs only the first 256 KB is read and the EXIF preview used; videos and HEIC still show icons, no companion thumbnails yet. **PH9 (Medium)** no "Import
new": the folder is chosen every time and nothing remembers what was imported; remember the folder
per phone, record imported items, mark them in the grid — **fixed** 2026-12-04 (Import new, folder remembered per phone, imported items marked by name and size in that folder). **PH10 (Low)** (**partly fixed** 2026-12-04: Pictures, WhatsApp images and video, Download, Movies added; no MediaStore albums) only Camera, Screenshots and
Screen recordings (`core/src/photos.rs:20-25`); add WhatsApp, Pictures, Download, Movies or albums
from MediaStore. **PH11 (Low)** grid basics: select all and shift-select, date headers, sort and
filter, zoom, Show in Finder; Fedora also lacks album filter, counts and a video placeholder.

### SY — Folder sync and auto-import

**SY1 · Medium · A sync can run twice at once on the same pair**
- **Fixed** (2026-12-04): per-pair lock in the core shared by plan, apply and the auto loop ("This sync is already running"); Mac Apply disabled with a spinner, Fedora keeps the dialog open with Apply disabled until done.
- Where: no lock between the auto loop (`core/src/ffi.rs:741-769`) and `apply_sync` (`:1879`); Mac Apply stays enabled with no spinner (`ManageViews.swift:225`, `:288-293`); Fedora closes the dialog at once (`linux/src/pages.rs:1667-1674`); both runs share one part file (`core/src/sync.rs:230-234`).
- Problem: a second click on Apply (or the 5-minute auto run) copies everything twice, one run
  fails on the shared part file, and a conflict copy can be overwritten, losing the desktop version.
- Fix: a per-pair lock in the core ("sync already running"); disable Apply with progress.

**SY2 · Medium · The first two-way sync of folders that already match marks every file as a conflict**
- **Fixed** (2026-12-04): with no history and equal sizes, the phone file is streamed and compared byte for byte (up to 4 GB per plan); identical files are recorded as in sync. Snapshots now keep the desktop mtime too, and a skipped conflict is no longer recorded, so it is offered again instead of being uploaded.
- Where: `core/src/sync.rs:67-69` (equal only within 2 s), `:109-115` (no snapshot → Conflict).
- Problem: copy a phone folder to the Mac with DroidDeck (which gives the copies today's date,
  FT4), then add a two-way pair: every file is a conflict. Ticking them duplicates everything;
  unticking and applying records them, and the next run uploads everything to the phone.
- Fix: with no snapshot and equal sizes, compare content (hash) and record the file as in sync.
  FT4 removes most of the trigger.

Gaps: **SY3 (Medium)** sync and auto-import are invisible: no progress, last run, result or
counts (`core/src/db.rs:149-156`, `core/src/ffi.rs:757-765`), copies bypass the transfer queue,
the interval is fixed at 5 min — **partly fixed** 2026-12-04: each pair shows when it last ran and the result (manual and auto) on Mac and Fedora; no progress bar, copies still bypass the queue, interval still 5 min. **SY4 (Medium, NV)** auto-import has no "only on USB or home
Wi-Fi" condition, so once pairs follow the phone (old C10) new videos could be pulled over
Tailscale on mobile data. **SY5 (Low)** review has no select all/none (300 deletes = 300 clicks; **fixed** 2026-12-04),
the phone folder is typed with no browser, Fedora has no computer-folder chooser and shows raw
names like `DeleteOnPhone` (raw names fixed 2026-12-04), a pair can't be edited without losing its snapshot. Old **C10** (first
bullet) is worse than it looked: any photo moved out of an auto-import folder is downloaded again
within 5 minutes, every time.

### MI — Mirroring and webcam (view-only after WP11)

**MI1 · Medium · Wi-Fi (link) mirroring does not follow phone rotation (NV)**
- **Fixed** (2026-12-04): a `DisplayListener` notices the new size; the encoder is rebuilt, the virtual display resized (one per projection on Android 14+) and a new session header sent. Not yet tried on the phone.
- Where: `ScreenMirror.kt:63-67` (size fixed once), `:86-93` (one session header, no display listener).
- Problem: turn the phone sideways for a video and the desktop keeps a portrait frame with a small
  letterboxed picture. The adb (scrcpy) path handles rotation.
- Fix: a `DisplayManager.DisplayListener`; on rotation recreate the encoder and virtual display
  and send a new session header (both desktops already handle it).

**MI2 · Low** Mac camera window: the quality picker is shown but `start_camera` ignores it, and
changing it restarts the camera and ends a recording (`MirrorView.swift:90-96`, `:196-209`;
`core/src/ffi.rs:1761-1767`). Hide it in camera mode. **Fixed** 2026-12-04.

Gaps: **MI3 (Medium)** no sound: `core/src/mirror.rs:135` always sends `audio=false`; scrcpy
forwards audio on Android 11+ (Opus, AudioToolbox on Mac, `opusdec` on Fedora, mute toggle).
**MI4 (Medium)** no Record or Screenshot in screen mode (camera mode only, `MirrorView.swift:80-89`;
Fedora passes `record: None`, `linux/src/mirror.rs:162`) — **partly fixed** 2026-12-04: Mac screen mode has Screenshot and Record ("Phone screen …"; a rotation ends the recording); Fedora still has neither. **MI5 (Low)** Fedora mirror lives inside
the main window: no separate window or fullscreen, and it doesn't follow USB ↔ Wi-Fi like the Mac.
**MI6 (Low)** webcam fixed at 1280 px, 30 fps, front or back; no lens, size, fps or microphone
choice although scrcpy supports them. Old **M12** matters more over Wi-Fi: the double start shows
two screen-capture prompts on the phone, and every quality change asks again. Old WP11 item 3:
once control is gone, "Phone apps" opens windows you can't touch; decide before working on it. **Done 2026-12-04:** "Phone apps" was removed with the rest of remote control (D4).

### CT — Contacts

**CT1 · Medium · Contacts export loses data**
- **Fixed** (2026-12-04): the phone builds the file with Android's own export (`Contacts.CONTENT_MULTI_VCARD_URI`, 100 lookup keys per request); the old simple cards stay as a fallback. Not yet tried on the phone.
- Where: `LinkService.kt:487-494`.
- Problem: `N:` gets the whole display name as the surname (Apple Contacts and Gmail import
  "Jan Smit" with no first name); every number becomes `TEL;TYPE=CELL`; addresses, birthdays,
  notes, websites and photos are dropped. As a backup it is lossy.
- Fix: use Android's own vCard export (`Contacts.CONTENT_MULTI_VCARD_URI`).

**CT2 · Low** Without the contacts permission the phone returns an empty list, so the Mac exports
an empty file and says "Exported 0 contacts" (`LinkService.kt:469`, `core/src/ffi.rs:1706-1714`);
reply with an error instead. **Fixed** 2026-12-04 (`ContactsReply.no_permission`; the core returns an error naming the permission). Gaps: **CT3 (Low)** Mac Contacts doesn't load on open or on phone
change, search ignores email and organisation, the sort is case- and accent-sensitive, rows can
collide on id, and there are no call, text or copy-number actions (`open_url_on_phone` with `tel:`
exists). Fedora has no Contacts page at all (old F25).

### ST — Speed test

**ST1 · Low** Fedora: the connection list is empty on first open and Run silently does nothing
(`linux/src/pages.rs:1509-1529`); reload on device change. **Fixed** 2026-12-04 (reloads when shown; Run says why it can't start). **ST2 · Low** adb "latency" times starting
a shell, not a round trip (`core/src/ffi.rs:1823`), so USB looks slower than the link; time a sync
round trip or relabel it. **ST3 (gap, Low)** no Cancel (a 500 MB test on slow Wi-Fi can't be
stopped, `core/src/speedtest.rs:174-192`) and history doesn't show which phone.

---

## Part 4 — Fix list

### Decisions needed from Hardus

| # | Question | Options |
| --- | --- | --- |
| D6 | How much of "notifications" goes? **Decided 2026-12-04: (b) remove all three** (mirroring, call alerts, Now Playing). DroidDeck's own "Received file" pop-ups stay. | **(a) Recommended:** remove phone-notification mirroring (pop-ups, tab, history, filters, replies) but keep call alerts and Now Playing; the phone keeps notification access only for those. **(b)** Remove everything that comes from the phone's notification listener, including call alerts and media controls; the phone app no longer asks for notification access. Either way: should DroidDeck's own "Received file" pop-ups also go (shown in the app instead)? |

Decisions D1–D5 from 2026-11-22 still apply (text-only clipboard, Wi-Fi adb stays on, trim the
RPM, remove remote control, sign the Mac app).

### Work packages, in order

Each is one or a few commits. Every package that reaches the Fedora app ends with
`scripts/release-linux.sh` (CLAUDE.md); batch where possible.

**P1 — Remove notifications, plus two one-line safety fixes.** NT1 (after D6); AP1
(`--user current` on uninstall) and AP2 (no Uninstall for DroidDeck itself). Quick, and it is what
bothers Hardus most day to day. Releases: Mac build, APK, RPM.

**P2 — Clipboard that just works.** CB1, CB2, CB3, CB4, CB7, CB8, CB9; old M4, M3, L3, L4, M9,
A13; then old WP1 in full (helper on Wi-Fi and Tailscale adb, text only, pull over the link L1,
M6, protocol version L13), which needs DV5 (keep Wi-Fi and Tailscale addresses), DV1 (don't tear
down the direct link), DV4 and DV19 (start at login, cold-start actions); CB6 (phone
text-selection action); CB5 (GNOME extension, F1, F2).
Done when the WP1 checks in the old audit pass, plus: copy A on the Mac, B on the phone, A on the
phone again → the Mac has A; and the reverse. Releases: Mac, APK, RPM.

**P3 — Files tab: sort, filter, search.** FM1, FM2, FM3, FM4. Done when: on both desktops a
folder sorts by name (natural), size, date and type, both directions; typing filters the folder;
searching "invoice" from the volume root lists matching files anywhere on the phone over USB and
over Wi-Fi; hidden files toggle; Fedora selects many files and downloads them in one go.
Releases: Mac, RPM (and APK for the link search op).

**P4 — Safe, fast, understandable copying.** First the old data-loss fixes in the same code: C1,
C2, C3, C11, C12, C13, C14 (old WP3, with its tests). Then FT1 (conflict prompt), FT2 and FT3
(route-independent jobs, resume), FT4 (dates), FT5 (speed), FT6 (phone-side jobs), FT7 (share to
desktop through the queue), FT8, FT9, FT10, FM11. Done when: unplugging USB mid-copy continues
over Wi-Fi; Retry continues where it stopped; a name clash asks; pulled photos keep their dates;
1,000 small files copy at least twice as fast as today (measure and record). Releases: Mac, APK, RPM.

**P5 — Files tab: moving around and working with files.** FM5 (move/copy on the phone), FM6
(drop on folders), FM7 (open without editing, Quick Look), FM8 (stale edit copy), FM9
(navigation), FM10 (status line, icons). Releases: Mac, RPM.

**P6 — Other features.** In this order: PH1 and SY1 (lose downloads or desktop versions); SY2,
PH2, PH3, CT1; DV2, DV3, DV20 (so problems can be diagnosed); MI1; the Low items area by area; then
the gaps, starting with PH8 and PH9 (cheap thumbnails, import only new), SY3, MI3, MI4, AP4.

**Then the 2026-11-22 work packages that are still open:** WP2 (pairing resilience), WP4
(security), WP5 (core robustness), WP6 (Mac), WP7 (Fedora), WP8 (Android), WP9 (release and docs),
WP10 (translations), WP11 (remove remote control). WP11 can be done together with P1, since both
remove features and touch the same screens.

### Rules for the agent doing the fixes

Part 4 of the 2026-11-22 audit applies unchanged (CLAUDE.md first; one branch; commit only your
own files; RPM after every Fedora-reaching change; `cargo test -p droiddeck-core --locked` before
each core commit; install the phone app only with `adb -P 5038 install -r --user current`, never
uninstall it; verify NV items on the device first). In addition:

- Record each fix in the **Fix notes** below and mark the finding "**Fixed** (date)". When a fix
  also closes an old finding, add a note to the 2026-11-22 file's Fix notes in the same commit.
- New protocol messages or ops (link search, async phone-side copy, clipboard request) need the
  protocol version bump of old L13 and a clear "Update DroidDeck on the phone" message.

---

## Fix notes

| Date | Agent / session | Findings | What was done | How verified | Commit | Still open |
| --- | --- | --- | --- | --- | --- | --- |
| 2026-12-04 | Claude (fix session) | NT1, AP1, AP2; DV7, DV16, DV28 won't fix | P1. Removed phone-notification mirroring, call alerts and Now Playing everywhere: phone `NotificationService` and its Notification access / restricted-settings rows; proto messages (Envelope tags 21–27 reserved); core exports, callbacks and the `notifications` / `notif_filters` tables (dropped on start, `notif_history` setting deleted); Mac Notifications tab, call banner, menu-bar media block, notification categories; Fedora Notifications page, gio phone notifications and actions; strings and docs. DroidDeck's own pop-ups stay. AP1: `pm uninstall --user current`, dialog names the app and says only the main user's copy goes. AP2: no Uninstall for `za.co.hbit.droiddeck` (UI hidden, core refuses). | `cargo test -p droiddeck-core --locked` (66 passed); Mac `xcodebuild` Release succeeded; `scripts/build-apk.sh` succeeded; Fedora `cargo check --workspace --all-targets` in fedora-builder:45; RPM via `scripts/release-linux.sh`. Not yet tried on the phone. | Remove phone notifications, call alerts and now playing; uninstall for the current user only | Volume control now only via media keys (DV22, P6). |
| 2026-12-04 | Claude (fix session) | CB1–CB10, DV1, DV4, DV5, DV19; old L1, L3, L4, L13, M3, M4, M6, M9, A13, F1, F2 | P2. **Core:** echo guards (`clipboard::EchoGuard`) drop only the first echo of our own write within 10 s and clear on any other text; one push per phone to its best route (`phone_targets`); a supervisor thread keeps one helper per ready phone on its best adb route and restarts it (`clip_supervisor_loop`); text only (helper stops reporting images, link image clips ignored); manual pull and the phone's Send skip the guards and re-emit an existing row; `clipboard_received(entry, apply)`; pull waits up to 3 s for the helper's TEXT/ERR and returns its error; over the link only, `ClipboardRequest` (Envelope 34, protocol 2) makes the phone post a tap-to-send notification and answer with what to do; `clipboard_status` for the device card; `clip_copied_from_history` moves a row to the top; helper file name carries a checksum so a changed helper is always pushed; `wait_for_phone` for cold-start actions; DV1: a direct link only moves to USB, adb tunnels over Wi-Fi/Tailscale come after direct addresses; DV5: Wi-Fi adb addresses merged (LAN first, Tailscale kept). **Phone:** helper drops its own write once and reports ERR on a forced GET; Send always sends; text-only Send; `ClipboardRequest` handling; "Send to desktop" in the text-selection menu (`PROCESS_TEXT`). **Mac:** no `ignoreNextPasteboard`; pasteboard set by taking over the change count; search kept in the model; auto-sync toggle bound to the model; history copy moves the row; password-manager and Finder file copies skipped; clipboard status on the device card; wait for a phone on Open With/Services; Start at login (`SMAppService`). **Fedora:** GNOME Shell extension `droiddeck-clipboard@hbit.co.za` (in the RPM and `install.sh`) relays copies over D-Bus (`desktop-clip` action, `PhoneClip` signal); focus fallback only reports real changes and sets a pending phone clip; image branch gone; history copy moves the row; clipboard status in device details; Settings: Turn on extension, Start at login (`--background`); messages become system notifications while the window is hidden; wait for a phone on `--send`. | `cargo test -p droiddeck-core --locked` (new tests: echo guard sequences, helper name, address merge, link `ClipboardRequest`); Mac Release build; APK build; Fedora `cargo check --workspace --all-targets` in fedora-builder:45; `node --check` on the extension. Not yet on the real phone or laptop. | Clipboard sync that just works: text only, one push per phone, helper supervisor, GNOME extension | Hardus: on the laptop enable the extension and test F1; on the phone, the WP1 done-list. Helper over Tailscale adb (WP1 item 1) not verified on the S25. |
| 2026-12-04 | Claude (fix session) | FM1, FM2, FM3, FM4 | P3. **Core:** `files::natural_cmp` / `sort_entries` (folders first, natural order) for every listing; `search_files(serial, root, query, limit, thorough)`: over adb a MediaStore query by default (about 1.3 s on the S25) and toybox `find … -iname … -exec stat` when Thorough is on (about 50 s, skips `Android/data`, `Android/obb`, `.thumbnails`); over the link `FileRequest.Op.SEARCH = 9` (`query`, `limit`; older phones fall back to walking with `list`); results capped (1–5000) and sorted. **Phone:** `SEARCH` walks with skips, 60 s deadline and the limit. **Mac:** sortable Table columns Name (natural), Size, Modified, Kind, plus Folder for results; order, Folders first, Show hidden and Thorough remembered; filter field filters as you type, Return or the magnifier searches the phone below the folder with a results banner, Cancel and Show in folder; selection kept on reload, Up selects the folder you came from. **Fedora:** second toolbar with filter (Enter searches the phone), Thorough, sort drop-down and direction (remembered in core settings), Show hidden toggle; search results banner with Cancel and Show in folder; Select mode with checkboxes, Ctrl+A, and an action bar with Select all, Copy to computer (one folder dialog for all) and Delete (one confirmation). | `cargo test -p droiddeck-core --locked` (search and MediaStore parser tests); MediaStore and `find` commands run by hand on the S25; Mac Release build; APK build; Fedora `cargo check --workspace --all-targets` in fedora-builder:45. Not yet clicked through on the laptop. | Files: sort, filter, search the phone, hidden files, multi-select | Copy/Move between phone folders from the selection (FM4 wording) comes with P4/P5; "Show more" past 2,000 results not added (limit raised instead). |
| 2026-12-04 | Claude (fix session) | Old C1, C2, C3, C11–C14; FT1–FT5, FT8–FT10, FM11; FT6 and FT7 partly | P4. **Core transfers:** `ConflictPolicy` (Replace, Skip, Keep both, Skip identical) per job, `push_conflicts` / `pull_conflicts` / `push_many` / `pull_many`; jobs find the phone's best route when they start, on Retry and after a failure (up to 30 s, FT2); Retry reuses the row and skips files already copied (FT3); pulled files and folders get the phone's dates, phone copies use `cp -rp` and the phone keeps dates on COPY (FT4); `TransferInfo` has `current_file`, `eta_secs`, `files_skipped` (FT9); Mac/Windows junk skipped (FT10); "Send to phone" keeps both, honours `send_folder` and tells the phone how many arrived and failed (FT8); shared files from the phone go through the queue and the outbox copy is deleted afterwards (FT7). **Speed (FT5):** adb `features` cached per device, sync sessions reused, all folders created in one `mkdir -p`, small new files pushed back to back with acknowledgements read in batches of 64, small files pulled with up to 16 requests ahead. **Phone:** file requests run off the control thread; long link operations wait up to 30 min (FT6). **Mac and Fedora:** Replace / Skip / Keep both prompt for uploads and downloads; default download folder in Settings (or ask every time); transfer rows with current file, time left and skipped count; Fedora rows updated in place with their own Cancel, Retry and Show in folder, a Clear button, and a searchable activity log with Clear log (Mac too); the folder reloads when a copy into it finishes (FM11). | `cargo test -p droiddeck-core --locked` (new: `move_guards`, `push_conflict_policies`, `pull_keeps_both_and_dates`, `retry_continues_where_it_stopped`, `junk_is_skipped`, WebDAV `short_reads_are_errors`); Mac Release build; APK build; Fedora `cargo check --workspace --all-targets` in fedora-builder:45. On the S25 over Wi-Fi adb with `droiddeck-cli` (old build = commit 77d2d4f): push 1,000 × 100 KB 67.9 s → 13.8 s, pull 77.2 s → 8.8 s (one 100 MB file: 9.6 s); all 1,000 files arrived, checksums match, phone dates kept on pull, no part files left. | Safe, fast copying: conflict prompt, resume, dates, pipelined adb transfers | FT6: no progress for phone-side copy/move/delete yet. FT7: the phone still copies a shared file into its outbox first and USB-only sharing needs the link. FT5 over the link (Wi-Fi without adb): one bulk connection per file still. Not yet clicked through in either app on the real phone. |
| 2026-12-04 | Claude (fix session) | FM5, FM6, FM7, FM8, FM9, FM10 | P5. **Core:** `copy_items` / `move_items` / `phone_conflicts` copy or move phone items between phone folders with Replace / Skip / Keep both (Replace copies next to the target first; a copy into its own folder is a duplicate); the phone moves across volumes by copy + delete; `open_copy` fetches a read-only copy through the transfer queue; edit in place remembers the phone file's size and date, re-opening after the phone changed starts from the phone's version and keeps unsaved local changes as "name (my changes)", and a save never replaces a phone file that changed meanwhile (it goes next to it as "name (copy)"); an old watcher no longer removes a newer session. **Mac:** Cut / Copy / Paste and Paste into folder in the context menu, a Paste button; folder rows take drops (from Finder: upload into that folder; rows dragged from the table: moved); double-click opens a fetched copy (Edit stays in the menu), space bar Quick Look; back / forward (⌘[ ⌘]), ⌘↑, ⌘⇧N, ⌫ delete, clickable path segments and a typed path (⌘L); status line with items, selection size and free space. **Fedora:** the same Cut / Copy / Paste (also in Select mode and Ctrl+X/C/V), folder rows take drops (from Nautilus: upload; from the mounted phone: move), activating a file opens a fetched copy, Back / Forward, an editable path (Ctrl+L), Delete, F2, Alt+Up/Left/Right, Ctrl+Shift+N, scroll position kept, Up focuses the folder you came from, type icons, status line. | `cargo test -p droiddeck-core --locked`; Mac Release build; APK build; Fedora `cargo check --workspace --all-targets` in fedora-builder:45. Not yet clicked through on the phone. | Files: move and copy on the phone, open vs edit, navigation, status line | Mac: dragging a row onto a folder pulls it to a temp folder first, then moves it on the phone (works, but wastes the pull for big files). Thumbnails (FM10) not added. Copy/move on the phone still has no progress (FT6). |
| 2026-12-04 | Claude (fix session) | PH1, PH2, PH3, PH4, PH7, PH9, SY1, SY2; PH8 partly; SY5 partly | P6 (first part). **Photos:** `prune_cache` keeps the new file and part files; only photos are prefetched; thumbnails read the first 256 KB of a JPEG and use its EXIF preview, decoded upright (`ImageReader` orientation, cache key `o.jpg`); `import_photos` remembers the folder per phone and skips identical files; `import_folder` / `imported_flags`. Mac: Import new, imported badge, selection counts only shown items. Fedora: gallery rewritten as a `GridView` with multi-select, count, imported badge, Import new, error shown on failed downloads. **Sync:** per-pair lock (`Inner::sync_lock`); first two-way sync compares content; snapshot keeps the desktop mtime (`lmtime`); skipped conflicts not recorded; Apply disabled while running on both apps; Fedora action names readable. | `cargo test -p droiddeck-core --locked` (69 passed, new `prune_keeps_the_new_file`, `exif_preview_and_orientation`, `first_two_way_sync_of_matching_folders`); Mac `xcodebuild` Release succeeded; Fedora `cargo check --workspace --all-targets` in fedora-builder:45; RPM via `scripts/release-linux.sh`. Not tried on the phone (offline). | Photos: upright cheap thumbnails, all items on Fedora, import new; sync lock and content compare | Video/HEIC thumbnails (PH8), video streaming, SY3–SY5. |
| 2026-12-04 | Claude (fix session) | CT1, CT2, DV2, DV3, DV20, MI1 | P6. **Contacts:** phone uses Android's vCard export, `no_permission` in `ContactsReply` (proto field 3) gives a clear error. **Link route:** `LinkManager::tunnel_serial`, `ffi::link_route`, `LinkStatus.route`; Mac Settings and Fedora show it; Fedora shows the last error. **Version:** `ffi::build_version()` uses `DROIDDECK_RELEASE` from `build-rpm.sh`; diagnostics extended; Fedora diagnostics file time-stamped. **Mirroring:** `ScreenMirror` rebuilds the encoder on rotation and sends a new session header. | `cargo test -p droiddeck-core --locked` (69 passed); Mac `xcodebuild` Release succeeded; `scripts/build-apk.sh` succeeded; Fedora `cargo check --workspace --all-targets` in fedora-builder:45; RPM via `scripts/release-linux.sh`. Not tried on the phone (offline). | Contacts via Android's vCard export; real link route; build number; mirroring follows rotation | Check vCard export and rotation on the S25. |
| 2026-12-04 | Claude (fix session) | DV6, DV9, DV10, DV11, DV12, DV13, DV14, DV15, DV18, DV25, AP4, PH5, PH6, MI2, ST1; AP3, PH10, MI4, SY5 partly | P6 Low items and gaps. **Core:** `probe_wifi` shared by the loop and Reconnect now; offline hint per transport; `link_serials`; link log lines; `set_setting("wifi_fallback","0")` disconnects learnt Wi-Fi routes; `adb_serial_for_apps`; `apps::install` takes a split-APK folder (`install-multiple`); photos error when nothing is readable, more albums. **Phone:** live connected status, remove-desktop confirmation, required-permission count, update error wording. **Mac:** phone app version, folder install, "Already there", sync select all/none, screen screenshot/record, quality picker hidden for the camera. **Fedora:** "Install split APK folder…", "Already there", sync select all/none, speed test reloads on show. | `cargo test -p droiddeck-core --locked` (69 passed); Mac `xcodebuild` Release succeeded; `scripts/build-apk.sh` succeeded; Fedora `cargo check --workspace --all-targets` in fedora-builder:45; RPM via `scripts/release-linux.sh`. Not tried on the phone (offline). | Low items: devices, phone screens, apps, photos, sync, mirroring, speed test | DV8, DV17, DV21–DV24, DV26, DV27, AP5, PH11, SY3, SY4, MI3, MI5, MI6, CT3, ST2, ST3. |
| 2026-12-04 | Claude (fix session) | SY3 partly; DV22 won't fix | Sync pair rows on Mac and Fedora show the last run time and result from `SyncPairInfo.last_run`/`last_result` (orange on Mac when it had errors). Merged the Mac and Fedora agent branches (see the 2026-11-22 audit's Fix notes). | Mac Release build; `fbuild cargo check --workspace --all-targets --locked`; core i18n tests. | Sync pairs show last run and result | SY3 progress and interval; MI3 (mirror audio) still open; Fedora MI4. |
