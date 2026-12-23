# DroidDeck agent instructions

DroidDeck is Hardus's personal Android ↔ Mac/Windows/Fedora app (README.md, docs/PLAN.md, docs/BUILD.md).
These rules apply to every coding agent (Claude, Codex or any other); AGENTS.md points here.

## Fedora RPM after every change (Hardus, 2026-11-18)

Hardus doesn't build on the Fedora laptop: he pulls this repo there and installs
`releases/linux/droiddeck-*.rpm` himself. So after **any change that reaches the Fedora app**
(`linux/`, `core/`, `Cargo.toml`/`Cargo.lock`, `proto/`, `scripts/build-rpm.sh`,
`scripts/fetch-*.sh`, `linux/packaging/`, the desktop entry or icon), the agent itself, on the Mac:

1. Commits its change to `main` (only its own files; never another session's uncommitted edits).
2. Runs:

   ```bash
   scripts/release-linux.sh
   ```

   It clones HEAD, runs `cargo test --workspace` and `scripts/build-rpm.sh` in the
   `fedora-builder:45` amd64 container (`fbuild` from `hardbouw/buildhost`, checked out next to
   this repo), installs the RPM in a plain fedora:45 container and checks `droiddeck --version`
   finds adb and scrcpy-server, then commits the new RPM to `releases/linux/` (replacing the old
   one) and pushes.
3. Tells Hardus the RPM name and the laptop command (`git pull`, then
   `sudo dnf install ./releases/linux/<rpm>`). Never run sudo on the laptop.

If the script fails, fix the cause; don't commit an RPM by hand. If Docker or buildhost is
missing, say so instead of skipping silently. Changes that only touch the Mac app (`mac/`), the
phone app (`android/`) or docs need no RPM.

## About page (AboutKit)

The About page on all three apps is the shared one from `../AboutKit` (Hardus's other apps have
the same page). Android: app › Settings › About (Settings › Phone details keeps the device ID,
certificate and link). Mac: DroidDeck menu › About DroidDeck, and Settings › About. Fedora: the
main menu › About DroidDeck, and Settings › About.

- `about-page.json` (repo root) is the ONE place for DroidDeck's **changelog and licences** on
  every platform: add a changelog entry for each release, and keep the licence groups in step
  with the real dependencies (Gradle, `Cargo.lock`, bundled adb/scrcpy-server). Licence texts
  that aren't Apache 2.0 live in `licenses/` and are linked with `"file"`.
- `about-app.json` + `about-icon.png` (repo root) are DroidDeck's tile in every app's apps list.
- Android picks AboutKit up at build time (`:about` module, `../../AboutKit/about`), so
  `../AboutKit` must be checked out next to this repo.
- Mac and Fedora use copies: after changing `about-page.json`, and **before each release**, run

  ```bash
  python3 -I ../AboutKit/tools/aboutkit.py sync
  ```

  It rewrites `mac/DroidDeck/About/`, `mac/AboutBundle/`, `linux/aboutkit/` and `windows/App/AboutKit/` (commit them;
  never edit them by hand). A change to `linux/aboutkit/` reaches the Fedora app, so the RPM rule
  above applies.

## Other rules

- One branch, `main`. No GitHub Actions; everything builds locally.
- `releases/mac` (zipped .app) and `releases/android` (APK) hold the newest builds, published on
  request. `releases/windows` holds the .exe that `windows/build.sh` makes (WPF, C#, in `windows/App`;
  no webcam there). Its `Generated/` files come from the core and from
  `scripts/gen-windows-strings.py` (the Mac's texts): never edit them by hand. There is no update
  server or in-app updater (docs/PLAN.md).
- Don't commit keys, keystores or `local.properties`; `vendor/` downloads stay git-ignored.

## Audits (Hardus, 2026-11-20)
Every audit (security, code, module, process, prompt or verification review) is saved as its own Markdown file in the root `Audits/` folder, named `<topic>-audit-YYYY-MM-DD.md`, in the same commit as any other work of that session (a report-only audit session commits just the audit file). When work fixes any of an audit's findings, append an entry to the **Fix notes** log at the bottom of that audit file in the same commit as the fix: date, agent/session, the findings fixed, what was done, how it was verified, the commit subject, and what is still open. Never delete findings; mark them fixed or won't fix with the reason.
