# DroidDeck agent instructions

Read and follow [CLAUDE.md](CLAUDE.md); it applies to every coding agent.

The rule that matters most: after any change that reaches the Fedora app, commit it to `main` and
run `scripts/release-linux.sh` on the Mac. It tests and builds the RPM in the `fedora-builder:45`
container, checks it installs and starts, commits it to `releases/linux/` and pushes. Hardus pulls
on the laptop and installs it himself.

## Audits (Hardus, 2026-11-20)
Every audit (security, code, module, process, prompt or verification review) is saved as its own Markdown file in the root `Audits/` folder, named `<topic>-audit-YYYY-MM-DD.md`, in the same commit as any other work of that session (a report-only audit session commits just the audit file). When work fixes any of an audit's findings, append an entry to the **Fix notes** log at the bottom of that audit file in the same commit as the fix: date, agent/session, the findings fixed, what was done, how it was verified, the commit subject, and what is still open. Never delete findings; mark them fixed or won't fix with the reason.
