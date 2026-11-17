# Spike: File Provider extension with the personal Apple ID team

**Result: NO — not usable.** The extension builds, signs and registers, but macOS never launches it, so the phone can't be browsed through it. DroidDeck uses the **WebDAV fallback** (a local WebDAV server mounted in Finder), which is built and tested.

Date: 17 Nov 2026 · MacBook Air M5 · macOS 27.0.1 · Xcode 27.2 · signing identity "Apple Development" (personal team, automatic signing).

## What was tried

Project: [`docs/spikes/file-provider/`](file-provider/) (XcodeGen `project.yml`). It has a minimal sandboxed host app and a minimal `NSFileProviderReplicatedExtension` that serves one read-only folder with one file (`hello.txt`). Both targets are sandboxed and share the app group `$(TeamIdentifierPrefix)za.co.hbit.droiddeck`.

```bash
cd docs/spikes/file-provider
xcodegen
xcodebuild -scheme FPSpike -allowProvisioningUpdates DEVELOPMENT_TEAM=<TEAMID> build
```

| Step | Result |
| --- | --- |
| Build and sign app + extension with the personal team (`-allowProvisioningUpdates`) | ✅ BUILD SUCCEEDED; entitlements (sandbox, app group) present on the `.appex` |
| Extension registered with the system (`pluginkit -m -p com.apple.fileprovider-nonui`) | ✅ `za.co.hbit.droiddeck.spike.fileprovider(1.0)` |
| `NSFileProviderManager.add(domain)` | ✅ Domain added; `~/Library/CloudStorage/FPSpike-DroidDeckSpike` appeared (Finder sidebar › Locations) |
| Finder / `ls` of the domain root | ❌ `ls: fts_read: Operation timed out` |
| Read `hello.txt` | ❌ `Operation timed out` |
| Extension process launched by `fileproviderd` | ❌ Never launched (no `FPSpikeExtension` process, no crash report) |
| Same, with the app copied to `~/Applications` | ❌ Same timeout, extension still never launched |

The test domain, the app and the extension registration were removed afterwards.

## Error

```
ls: fts_read: Operation timed out
cat: …/Library/CloudStorage/FPSpike-DroidDeckSpike/hello.txt: Operation timed out
```

`fileproviderd` accepted the domain but never started the extension. `log show` returned no entries for `fileproviderd` from this account, so the exact refusal reason wasn't visible. The usual causes are a development-signed extension without a provisioning profile that carries the app group, or an extension that isn't notarised. Neither can be fixed with the free personal team.

## Decision: WebDAV fallback (implemented)

- `droiddeck-core` runs a small WebDAV class 1+2 server on `127.0.0.1` (random port) for each mounted phone (`core/src/webdav.rs`). The root lists the storage volumes (`Internal storage`, `SD card (XXXX-XXXX)`).
- The Mac app mounts it with `mount_webdav -S -v "<phone name>" http://127.0.0.1:<port>/ ~/.droiddeck/mnt/<phone name>`. It then shows under Finder › Locations, supports drag and drop both ways, and apps can save back into it (edit in place).
- Finder's `._*` AppleDouble and `.DS_Store` files are kept in memory and never written to the phone.
- Tested by `core/tests/webdav.rs` (PROPFIND, GET with ranges, PUT over an existing file, MKCOL, MOVE, COPY with `Overwrite: F`, LOCK, DELETE, root protection) and against an Android 15 emulator in `core/examples/e2e.rs`.
- The same server is used on Fedora (`gio mount dav://…`), which also gives non-GIO apps a FUSE path under `/run/user/$UID/gvfs/`.

If a paid developer account is used later, retry this spike with a provisioning profile that includes the app group, and with the app in `/Applications`.
