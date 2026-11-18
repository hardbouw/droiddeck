# DroidDeck agent instructions

Read and follow [CLAUDE.md](CLAUDE.md); it applies to every coding agent.

The rule that matters most: after any change that reaches the Fedora app, commit it to `main` and
run `scripts/release-linux.sh` on the Mac. It tests and builds the RPM in the `fedora-builder:45`
container, checks it installs and starts, commits it to `releases/linux/` and pushes. Hardus pulls
on the laptop and installs it himself.
