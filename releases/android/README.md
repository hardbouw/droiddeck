# Android

`DroidDeck-<version>-<build>.apk`: the phone companion app, release build signed with the Toolify
key by `scripts/build-apk.sh` from a clean clone of `main`. Only the newest build is kept here.

Install or update it with:

```bash
adb install -r --user current releases/android/DroidDeck-*.apk
```
