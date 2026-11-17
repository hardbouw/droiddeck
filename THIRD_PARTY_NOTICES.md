# Third-party notices

DroidDeck bundles or uses the following third-party software. Add entries as dependencies are introduced.

| Component | Used for | Licence |
| --- | --- | --- |
| Android SDK Platform-Tools (`adb`) | USB and wireless ADB connection | Apache License 2.0 |
| scrcpy-server v5.0.1 (Genymobile) | Screen mirroring and remote control; the clipboard helper follows the same approach | Apache License 2.0 |
| libmtp | MTP devices (not bundled; loaded at runtime with `dlopen` if installed) | LGPL 2.1, linked dynamically |
| Rust crates (rustls, ring, rusqlite/SQLite, prost, image, tiny_http, mdns-sd, qrcode, uniffi, gtk-rs, gstreamer-rs, …) | Desktop apps | MIT / Apache 2.0 (SQLite public domain) |
| AndroidX, Jetpack Compose, CameraX, protobuf-javalite | Companion app | Apache License 2.0 |
| Google ML Kit barcode scanning | Companion app QR pairing | ML Kit Terms of Service |

Full licence texts and where each component ships: [licenses/](licenses/README.md).
