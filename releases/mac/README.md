# Mac

`DroidDeck-<version>-<build>-mac-arm64.zip`: the Release build of the Mac app (Apple silicon),
built with `xcodebuild` from a clean clone of `main` (docs/BUILD.md), with adb and scrcpy-server
bundled. Signed "to run locally" (ad hoc), not notarized. Only the newest build is kept here.

Unzip, move `DroidDeck.app` to `/Applications` and open it once, then choose Open Anyway under
System Settings → Privacy & Security (or
`xattr -dr com.apple.quarantine /Applications/DroidDeck.app`).
