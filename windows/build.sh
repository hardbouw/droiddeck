#!/usr/bin/env bash
# Builds and tests the Windows app on the Mac. Needs Rust with the x86_64-pc-windows-gnu target,
# zig and cargo-zigbuild (the core), and Docker (Microsoft's .NET SDK, for the app).
#   windows/build.sh            tests, then releases/windows/DroidDeck-<version>-<build>-windows-x64.exe
#   windows/build.sh --test     tests, then windows/build/DroidDeck.exe only
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
cd "$ROOT"
BINDGEN=v0.10.0+v0.29.4   # the C# generator for the uniffi version in Cargo.lock (0.29)
TOOLS=windows/App/Tools OUT=windows/build
mkdir -p "$TOOLS" "$OUT" windows/App/Generated

# The core as a DLL, and its C# bindings. The generator reads a Mac build of the same code.
[ -x "target/tools/bin/uniffi-bindgen-cs" ] || cargo install -q --locked --root target/tools --tag "$BINDGEN" --git https://github.com/NordSecurity/uniffi-bindgen-cs uniffi-bindgen-cs
cargo-zigbuild rustc -q -p droiddeck-core --lib --release --locked --target x86_64-pc-windows-gnu --crate-type cdylib
cargo rustc -q -p droiddeck-core --lib --locked --crate-type cdylib
target/tools/bin/uniffi-bindgen-cs --library target/debug/libdroiddeck_core.dylib --out-dir windows/App/Generated --no-format >/dev/null
python3 scripts/gen-windows-strings.py

PLATFORM_TOOLS_OS=win PLATFORM_TOOLS_DEST="$ROOT/vendor/platform-tools-win" scripts/fetch-platform-tools.sh
scripts/fetch-scrcpy-server.sh
cp target/x86_64-pc-windows-gnu/release/droiddeck_core.dll vendor/scrcpy-server vendor/platform-tools-win/{adb.exe,AdbWinApi.dll,AdbWinUsbApi.dll} "$TOOLS/"

# Same numbering as the other apps: the marketing version and the number of commits.
VERSION="$(sed -n '/workspace.package/,/^$/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
BUILD="$(git rev-list --count HEAD)"
# Source is copied inside the container, so no bin/obj folders land in the project.
docker run --rm --memory 3g -v "$ROOT/windows:/src:ro" -v "$ROOT/$OUT:/out" -v droiddeck-nuget:/root/.nuget \
  -e DOTNET_CLI_TELEMETRY_OPTOUT=1 -e DOTNET_NOLOGO=1 mcr.microsoft.com/dotnet/sdk:10.0 bash -euc "
    mkdir /build && cp -r /src/App /src/Tests /build && cd /build
    dotnet test Tests -nologo -v q
    dotnet publish App -c Release -nologo -v q -p:Version=$VERSION.$BUILD -p:InformationalVersion=$VERSION -o /tmp/pub
    cp /tmp/pub/DroidDeck.exe /out/"
if [ "${1:-}" != --test ]; then
  rm -f releases/windows/DroidDeck-*.exe
  cp "$OUT/DroidDeck.exe" "releases/windows/DroidDeck-$VERSION-$BUILD-windows-x64.exe"
fi
ls -l "$OUT/DroidDeck.exe" releases/windows
