# Licences of bundled components

| Component | Where it ships | Licence | Text |
| --- | --- | --- | --- |
| Android SDK Platform-Tools (`adb`) | Mac app `Contents/Resources/platform-tools/`, Fedora `~/.local/share/droiddeck/platform-tools/` | Apache 2.0 | [APACHE-2.0.txt](APACHE-2.0.txt); full upstream notices in `platform-tools/NOTICE.txt` (shipped next to `adb`) |
| scrcpy-server v5.0.1 (Genymobile) | Mac app `Contents/Resources/scrcpy-server`, Fedora `~/.local/share/droiddeck/scrcpy-server`; pushed to the phone's `/data/local/tmp` while mirroring | Apache 2.0 | [APACHE-2.0.txt](APACHE-2.0.txt) — copyright Genymobile and Romain Vimont |
| libmtp | Not bundled. Loaded at runtime with `dlopen` if installed (`brew install libmtp` / `dnf install libmtp`) | LGPL 2.1 | https://github.com/libmtp/libmtp/blob/master/COPYING |
| Rust crates (rustls, ring, rusqlite/SQLite, prost, image, tiny_http, mdns-sd, qrcode, uniffi, gtk-rs, gstreamer-rs, …) | Statically linked into the desktop apps | MIT and/or Apache 2.0 (SQLite: public domain; ring: ISC-style) | `cargo tree` lists them; each crate's licence is in `~/.cargo/registry` |
| AndroidX, Jetpack Compose, CameraX, Kotlin, Anthropic Java SDK (OkHttp, Jackson) | Companion APK | Apache 2.0 | [APACHE-2.0.txt](APACHE-2.0.txt) |
| protobuf-javalite | Companion APK | BSD 3-Clause | [PROTOBUF-BSD-3-CLAUSE.txt](PROTOBUF-BSD-3-CLAUSE.txt) |
| MIT / ISC / MPL 2.0 Rust crates (gtk-rs, rusqlite, fuser; libloading, ring; UniFFI) | Desktop apps | MIT, ISC, MPL 2.0 | [MIT.txt](MIT.txt), [ISC.txt](ISC.txt), [MPL-2.0.txt](MPL-2.0.txt) |
| Google ML Kit barcode scanning | Companion APK (QR pairing) | ML Kit Terms of Service | https://developers.google.com/ml-kit/terms |
