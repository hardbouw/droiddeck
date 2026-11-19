# Mac

`DroidDeck-<version>-<build>-mac-arm64.zip`: the Release build of the Mac app (Apple silicon),
built with `xcodebuild` from a clean clone of `main` (docs/BUILD.md), with adb and scrcpy-server
bundled. Signed "to run locally" (ad hoc), not notarized. Only the newest build is kept here.

Unzip, move `DroidDeck.app` to `/Applications`, and the first time right-click it → Open (or
`xattr -dr com.apple.quarantine /Applications/DroidDeck.app`).
