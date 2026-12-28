#!/bin/bash
set -euo pipefail
: "${RELEASE_VERSION:?missing release version}"
: "${APPLE_TEAM_ID:?missing expected team ID}"

archive="dist/Seyal-$RELEASE_VERSION-darwin-arm64.app.zip"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(cd dist && shasum -a 256 -c SHA256SUMS)
unzip -Z1 "$archive" > "$work/entries"
test -s "$work/entries"
# Reject paths outside the expected bundle, absolute/relative traversal and
# alternate path separators before extraction. Normal helper symlinks remain.
if grep -Ev '^Seyal[.]app/' "$work/entries" ||
   grep -E '(^|/)[.]{1,2}(/|$)|//|\\' "$work/entries"; then
  echo "::error::Final ZIP must contain only Seyal.app."
  exit 1
fi
ditto -x -k "$archive" "$work"
app="$work/Seyal.app"
helper="$app/Contents/Helpers/SeyalService.app"
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")" = dev.seyal.term
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$helper/Contents/Info.plist")" = dev.seyal.term.service
for executable in "$app/Contents/MacOS/seyal-term" "$app/Contents/MacOS/seyalctl" "$helper/Contents/MacOS/seyal-term-service"; do
  test -x "$executable"
  test "$(lipo -archs "$executable")" = arm64
done
codesign --verify --deep --strict --verbose=2 "$app"
for item in "$app" "$app/Contents/MacOS/seyalctl" "$helper"; do
  info=$(codesign -dv --verbose=4 "$item" 2>&1)
  printf '%s\n' "$info" | grep -Fx "TeamIdentifier=$APPLE_TEAM_ID" >/dev/null
  printf '%s\n' "$info" | grep '^Authority=Developer ID Application:' >/dev/null
done
xcrun stapler validate "$app"
assessment=$(spctl --assess --type execute --verbose=4 "$app" 2>&1)
printf '%s\n' "$assessment"
printf '%s\n' "$assessment" | grep -Fx 'source=Notarized Developer ID'
# Check that the bytes verified are still the bytes to be published.
(cd dist && shasum -a 256 -c SHA256SUMS)
