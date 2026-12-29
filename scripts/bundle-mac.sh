#!/bin/sh
# Builds an app bundle (ad-hoc signed, unnotarized) from a release build of seyal-term.
# SEYAL_CHANNEL picks the install it is: `dev` (default) is "Seyal Dev" with its own bundle id,
# socket, state and config, so it runs beside the released app; `release` is Seyal itself.
# seyal-term provides the window, runtime, CLI (--ctl) and MCP (--mcp). The background runtime
# uses a copy with a separate bundle identity so Launch Services can reopen the window.
# Run through crates/seyal-core/scripts/with-zig.sh (the Makefile does).
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)" = Darwin ] || { echo "bundle is macOS only" >&2; exit 1; }
channel=${SEYAL_CHANNEL:-dev}
case "$channel" in
    release) name=Seyal; id=dev.seyal.term; default_app=target/Seyal.app; icon_flag= ;;
    dev) name="Seyal Dev"; id=dev.seyal.term.dev; default_app=target/Seyal-Dev.app; icon_flag=--dev ;;
    *) echo "SEYAL_CHANNEL must be release or dev, not $channel" >&2; exit 2 ;;
esac
# A versioned build is a release artifact: refuse to ship one under the development identity.
if [ -n "${SEYAL_BUNDLE_VERSION:-}" ] && [ "$channel" != release ]; then
    echo "SEYAL_BUNDLE_VERSION needs SEYAL_CHANNEL=release" >&2
    exit 2
fi
export SEYAL_CHANNEL="$channel"
app=${1:-$default_app}
ver=${SEYAL_BUNDLE_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' crates/seyal-term/Cargo.toml | head -1)}
# A tagged release tells the binary which release it is (the update check compares against it).
# Apple bundle version fields remain numeric for SemVer prereleases, so beta suffixes are omitted there.
bundle_ver=${ver%%-*}
case "${SEYAL_BUNDLE_VERSION:-}" in
    [0-9][0-9][0-9][0-9].[0-9][0-9].[0-9][0-9]|[0-9]*.[0-9]*.[0-9]*|[0-9]*.[0-9]*.[0-9]*-beta.[0-9]*) export SEYAL_RELEASE="$SEYAL_BUNDLE_VERSION" ;;
esac
cargo build --release --locked -p seyal-term -p seyal-core --bin seyal-term --bin seyalctl
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/seyal-term "$app/Contents/MacOS/seyal-term"
cp target/release/seyalctl "$app/Contents/MacOS/seyalctl"
helper="$app/Contents/Helpers/SeyalService.app"
mkdir -p "$helper/Contents/MacOS"
cp target/release/seyal-term "$helper/Contents/MacOS/seyal-term-service"
# Core finds both entry points next to the service. Register MCP against the outer executable.
ln -s ../../../../MacOS/seyalctl "$helper/Contents/MacOS/seyalctl"
ln -s ../../../../MacOS/seyal-term "$helper/Contents/MacOS/seyal-term"
cat > "$helper/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>$name Service</string>
    <key>CFBundleIdentifier</key><string>$id.service</string>
    <key>CFBundleExecutable</key><string>seyal-term-service</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$bundle_ver</string>
    <key>CFBundleVersion</key><string>$bundle_ver</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
cp LICENSE "$app/Contents/Resources/LICENSE"
cp crates/seyal-term/assets/process-marks/NOTICES.txt "$app/Contents/Resources/PROCESS_MARK_NOTICES.txt"
python3 -I crates/seyal-core/scripts/supply-chain.py --engine-notices "$app/Contents/Resources/ENGINE_NOTICES.txt"

# Icon: drawn by scripts/make-icon.py, then iconutil.
set_icon=0
if command -v python3 >/dev/null && command -v iconutil >/dev/null && command -v sips >/dev/null; then
    tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
    set_icon=1
    python3 -I scripts/make-icon.py $icon_flag "$tmp/base.png" 1024
    mkdir "$tmp/Seyal.iconset"
    for s in 16 32 128 256 512; do
        sips -z $s $s "$tmp/base.png" --out "$tmp/Seyal.iconset/icon_${s}x${s}.png" >/dev/null
        d=$((s * 2))
        sips -z $d $d "$tmp/base.png" --out "$tmp/Seyal.iconset/icon_${s}x${s}@2x.png" >/dev/null
    done
    iconutil -c icns "$tmp/Seyal.iconset" -o "$app/Contents/Resources/Seyal.icns"
else
    echo "warning: python3/iconutil/sips missing; bundle has no icon" >&2
fi

{
cat <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>$name</string>
    <key>CFBundleDisplayName</key><string>$name</string>
    <key>CFBundleIdentifier</key><string>$id</string>
    <key>CFBundleExecutable</key><string>seyal-term</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$bundle_ver</string>
    <key>CFBundleVersion</key><string>$bundle_ver</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
    <key>LSUIElement</key><false/>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSPrincipalClass</key><string>NSApplication</string>
PLIST
[ "$set_icon" = 1 ] && echo '    <key>CFBundleIconFile</key><string>Seyal</string>'
cat <<PLIST
</dict>
</plist>
PLIST
} > "$app/Contents/Info.plist"

codesign --force --sign - "$helper"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "built $app ($channel channel, ad-hoc signed, for local testing)"
