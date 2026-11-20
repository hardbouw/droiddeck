# DroidDeck agent instructions

DroidDeck is Hardus's personal Android ↔ Mac/Fedora app (README.md, docs/PLAN.md, docs/BUILD.md).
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

## Other rules

- One branch, `main`. No GitHub Actions; everything builds locally.
- `releases/mac` (zipped .app) and `releases/android` (APK) hold the newest builds, published on
  request; `releases/windows` is on hold until Hardus starts a Windows app. There is no update
  server or in-app updater (docs/PLAN.md).
- Don't commit keys, keystores or `local.properties`; `vendor/` downloads stay git-ignored.

## Audits (Hardus, 2026-11-20)
Every audit (security, code, module, process, prompt or verification review) is saved as its own Markdown file in the root `Audits/` folder, named `<topic>-audit-YYYY-MM-DD.md`, in the same commit as any other work of that session (a report-only audit session commits just the audit file). When work fixes any of an audit's findings, append an entry to the **Fix notes** log at the bottom of that audit file in the same commit as the fix: date, agent/session, the findings fixed, what was done, how it was verified, the commit subject, and what is still open. Never delete findings; mark them fixed or won't fix with the reason.
