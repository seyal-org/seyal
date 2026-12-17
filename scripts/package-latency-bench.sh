#!/bin/sh
# Package the opt-in input-to-visible latency helper as its own app bundle (docs/perf-harness.md).
# macOS attaches Accessibility and Screen Recording to a binary's identity: this bundle (id
# dev.seyal.latency-bench) is the only thing that should ever hold them. Nothing here requests a
# permission; it only builds and ad-hoc signs the bundle.
#   scripts/package-latency-bench.sh <path/to/seyal-latency-bench> <output dir>
# An ad-hoc signature is tied to the exact binary: after rebuilding, repackage and grant again.
set -eu
[ $# -eq 2 ] || { echo "usage: $0 <seyal-latency-bench binary> <output dir>" >&2; exit 2; }
bin=$1
out=$2
[ -x "$bin" ] || { echo "not an executable: $bin" >&2; exit 2; }
[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 2; }
id=dev.seyal.latency-bench
app="$out/seyal-latency-bench.app"
[ ! -e "$app" ] || { echo "refusing to overwrite $app" >&2; exit 2; }
mkdir -p "$app/Contents/MacOS"
# A failed packaging must not leave a half-built bundle that blocks the next attempt.
trap 'rc=$?; [ "$rc" -eq 0 ] || rm -rf -- "$app"' EXIT
cp -- "$bin" "$app/Contents/MacOS/seyal-latency-bench"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>$id</string>
  <key>CFBundleName</key><string>seyal-latency-bench</string>
  <key>CFBundleExecutable</key><string>seyal-latency-bench</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - --identifier "$id" "$app"
codesign --verify --strict "$app"
echo "bundle: $app"
echo "identifier: $id"
echo "binary sha256: $(shasum -a 256 "$app/Contents/MacOS/seyal-latency-bench" | cut -d' ' -f1)"
echo "from a shell in the bench account's own desktop session (not su or ssh), start every command through Launch Services, never by typing the path (macOS would charge the terminal):"
echo "  mkdir -m 700 -p \"\$HOME/seyal-bench-out\""
echo "  open -W -n --stdout \"\$HOME/seyal-bench-out/out.log\" --stderr \"\$HOME/seyal-bench-out/err.log\" \"$app\" --args request; cat \"\$HOME/seyal-bench-out/out.log\" \"\$HOME/seyal-bench-out/err.log\""
echo "then toggle the app on in System Settings > Privacy & Security, and run it again with --args check (docs/perf-harness.md has the bench function)"
