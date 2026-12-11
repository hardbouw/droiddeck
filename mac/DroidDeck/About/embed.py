#!/usr/bin/env python3
"""
Embeds an AboutKit data bundle in the SwiftUI page's code, so apps need no resources.

    python3 -I embed.py <dest-dir> <bundle-dir>

Writes <dest-dir>/AboutBundleData.swift: every file of the bundle (about.json, icons/, images/,
licences/) as a base64 string, read by `AboutBundle.embedded`. `aboutkit.py sync` runs this after
copying Sources/AboutKit/ into the app, so the copied folder compiles as plain source files (an
Xcode target or a swiftc build script) with no SwiftPM resources or Bundle.module.
"""
import base64, sys
from pathlib import Path


def main():
    if len(sys.argv) != 3:
        sys.exit("usage: embed.py <dest-dir> <bundle-dir>")
    dest, bundle = Path(sys.argv[1]), Path(sys.argv[2])
    if not (bundle / "about.json").is_file():
        sys.exit(f"embed.py: no about.json in {bundle}")
    files = sorted(p for p in bundle.rglob("*") if p.is_file() and not p.name.startswith("."))
    lines = [
        "// Made by embed.py from the AboutKit data bundle; don't edit, run aboutkit.py sync again instead.",
        "// Each file of the bundle by its path, base64-encoded. Read by AboutBundle.embedded.",
        "let aboutEmbeddedBundleFiles: [String: String] = [",
    ]
    for p in files:
        rel = p.relative_to(bundle).as_posix().replace("\\", "\\\\").replace('"', '\\"')
        data = base64.b64encode(p.read_bytes()).decode("ascii")
        lines.append(f'    "{rel}": "{data}",')
    lines.append("]")
    (dest / "AboutBundleData.swift").write_text("\n".join(lines) + "\n")
    print(f"embed.py: {len(files)} files -> {dest / 'AboutBundleData.swift'}")


if __name__ == "__main__":
    main()
