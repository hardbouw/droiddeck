# Linux (Fedora)

`droiddeck-<version>-<commits>.fc45.x86_64.rpm`, built on the Mac in the `fedora-builder:45`
container by `scripts/release-linux.sh`, which every agent runs after a change to the Fedora app.
Only the newest RPM is kept here. On the laptop, `git pull` and then:

```bash
sudo dnf install ./droiddeck-*.fc45.x86_64.rpm
```

Then, once per user, the Nautilus script:

```bash
install -Dm755 /usr/share/droiddeck/send-to-phone.sh ~/.local/share/nautilus/scripts/"Send to phone (DroidDeck)"
```
