#!/bin/sh
# Builds target/Seyal.app (ad-hoc signed, unnotarized) from a release build of seyal-term.
# seyal-term is the whole product: the window, the runtime, the CLI (--ctl) and MCP (--mcp).
# seyalctl ships beside it: agent hooks run it (`$SEYAL_CLI agent report`) and the panes' SEYAL_CLI
# points at the one next to the app binary.
# Run through crates/seyal-core/scripts/with-zig.sh (the Makefile does).
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)" = Darwin ] || { echo "bundle is macOS only" >&2; exit 1; }
app=${1:-target/Seyal.app}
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
cp LICENSE "$app/Contents/Resources/LICENSE"
python3 -I crates/seyal-core/scripts/supply-chain.py --engine-notices "$app/Contents/Resources/ENGINE_NOTICES.txt"

# Icon: drawn by scripts/make-icon.py, then iconutil.
set_icon=0
if command -v python3 >/dev/null && command -v iconutil >/dev/null && command -v sips >/dev/null; then
    tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
    set_icon=1
    python3 -I scripts/make-icon.py "$tmp/base.png" 1024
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
    <key>CFBundleName</key><string>Seyal</string>
    <key>CFBundleDisplayName</key><string>Seyal</string>
    <key>CFBundleIdentifier</key><string>dev.seyal.term</string>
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

codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "built $app (ad-hoc signed, for local testing)"
