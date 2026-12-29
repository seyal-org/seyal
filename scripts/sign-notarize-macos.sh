#!/bin/bash
# Sign and notarize the built release on an ephemeral macOS runner.
set -euo pipefail
: "${APPLE_CERTIFICATE_P12_BASE64:?missing certificate}"
: "${APPLE_CERTIFICATE_PASSWORD?missing certificate password variable}"
: "${APPLE_TEAM_ID:?missing team ID}"
: "${APPLE_ID:?missing Apple ID}"
: "${APPLE_APP_SPECIFIC_PASSWORD:?missing notarization password}"
: "${RELEASE_VERSION:?missing release version}"
: "${RELEASE_CHANNEL:?missing channel}"
. "$(dirname "$0")/macos-channel.sh"
macos_channel "$RELEASE_CHANNEL"
umask 077
# Retain the runner search list and restore it even when signing fails.
original_keychains=$(security list-keychains -d user)
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/seyal-sign.XXXXXX")
keychain="$work/signing.keychain-db"
cleanup() {
  python3 -I -c 'import shlex,subprocess,sys; subprocess.run(["security","list-keychains","-d","user","-s",*shlex.split(sys.argv[1])],check=True)' "$original_keychains" >/dev/null 2>&1 || true
  security delete-keychain "$keychain" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
keychain_step() {
  local label=$1
  shift
  echo "Keychain step: $label"
  if ! "$@" >/dev/null; then
    echo "::error::Keychain step failed: $label"
    exit 1
  fi
}
keychain_password=$(openssl rand -hex 32)
keychain_step "create temporary keychain" security create-keychain -p "$keychain_password" "$keychain"
keychain_step "set keychain timeout" security set-keychain-settings -lut 21600 "$keychain"
keychain_step "unlock temporary keychain" security unlock-keychain -p "$keychain_password" "$keychain"
keychain_step "register temporary keychain in search list" python3 -I -c 'import shlex,subprocess,sys; subprocess.run(["security","list-keychains","-d","user","-s",sys.argv[1],*shlex.split(sys.argv[2])],check=True)' "$keychain" "$original_keychains"
python3 -I -c 'import base64,os,sys; sys.stdout.buffer.write(base64.b64decode(os.environ["APPLE_CERTIFICATE_P12_BASE64"], validate=True))' > "$work/identity.p12"
chmod 600 "$work/identity.p12"
keychain_step "import PKCS12 identity" security import "$work/identity.p12" -f pkcs12 -k "$keychain" -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign -T /usr/bin/security
rm "$work/identity.p12"
# The PKCS12 may already include the Developer ID G2 intermediate.
curl --fail --silent --show-error --location https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer -o "$work/developer-id-g2.cer"
openssl x509 -inform DER -in "$work/developer-id-g2.cer" -noout >/dev/null
intermediate_sha256=$(shasum -a 256 "$work/developer-id-g2.cer" | awk '{print $1}')
if security find-certificate -a -Z "$keychain" | awk -v digest="$intermediate_sha256" '
  $1 == "SHA-256" && $2 == "hash:" && tolower($3) == digest { found = 1 }
  END { exit !found }
'; then
  echo "Keychain step: Developer ID intermediate already present"
else
  keychain_step "import Developer ID intermediate" security import "$work/developer-id-g2.cer" -k "$keychain"
fi
echo "Keychain step: verify Developer ID signing identity"
if ! identities=$(security find-identity -v -p codesigning "$keychain"); then
  echo "::error::Could not enumerate signing identities in the temporary keychain."
  exit 1
fi
identity=$(printf '%s\n' "$identities" | awk -v team="($APPLE_TEAM_ID)" '
  /"Developer ID Application:/ {
    line=$0
    sub(/[[:space:]]+$/, "", line)
    suffix=team "\""
    if (substr(line, length(line)-length(suffix)+1) == suffix) print $2
  }
')
if [[ ! "$identity" =~ ^[0-9A-Fa-f]{40}$ ]]; then
  echo "::error::Expected exactly one valid Developer ID Application identity for the configured team."
  exit 1
fi
# The prior -s filter matches only keys marked as signing-capable.
# Select private keys in this freshly created keychain instead, and keep the ACL restricted.
keychain_step "locate imported private key" security find-key -t private "$keychain"
keychain_step "configure signing key permissions" security set-key-partition-list -S apple-tool:,apple:,codesign: -t private -k "$keychain_password" "$keychain"
archive="Seyal-$RELEASE_VERSION-darwin-arm64.app.zip"
ditto -x -k "dist/$archive" "$work"
app="$work/$app_file"
helper="$app/Contents/Helpers/SeyalService.app"
test -x "$app/Contents/MacOS/seyal-term"
test -x "$app/Contents/MacOS/seyalctl"
test -x "$helper/Contents/MacOS/seyal-term-service"
sign() {
  codesign --force --sign "$identity" --keychain "$keychain" --options runtime --timestamp "$1"
}
# Sign real files before the helper and outer bundle. Preserve existing symlinks.
echo "Signing Seyal executables and nested helper"
sign "$app/Contents/MacOS/seyal-term"
sign "$app/Contents/MacOS/seyalctl"
sign "$helper"
sign "$app"
codesign --verify --deep --strict --verbose=2 "$app"
ditto -c -k --keepParent "$app" "$work/submit.zip"
echo "Submitting to Apple notarization"
if ! xcrun notarytool submit "$work/submit.zip" \
  --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
  --password "$APPLE_APP_SPECIFIC_PASSWORD" --wait --output-format json > "$work/result.json"; then
  echo "::error::Apple notarization submission failed."
  exit 1
fi
status=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1])).get("status", ""))' "$work/result.json")
submission=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1])).get("id", ""))' "$work/result.json")
echo "Notarization: $status; submission: $submission"
if [ "$status" != Accepted ]; then
  if [[ "$submission" =~ ^[0-9a-fA-F-]{36}$ ]]; then
    xcrun notarytool log "$submission" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
      --password "$APPLE_APP_SPECIFIC_PASSWORD" || true
  fi
  echo "::error::Apple notarization was not accepted."
  exit 1
fi
xcrun stapler staple "$app"
xcrun stapler validate "$app"
spctl --assess --type execute --verbose=4 "$app"
rm "dist/$archive"
ditto -c -k --keepParent "$app" "dist/$archive"
(cd dist && shasum -a 256 "$archive" > SHA256SUMS)
if [ "$RELEASE_CHANNEL" != alpha ]; then
  python3 -I scripts/homebrew-cask.py "dist/$archive" --channel "$RELEASE_CHANNEL" > dist/seyal.rb
fi

# The release job uses this result only after independently checking the final ZIP.
# Diagnostics using a historical fixture leave this unset.
if [ -n "${SEYAL_NOTARY_RESULT_PATH:-}" ]; then
  cp "$work/result.json" "$SEYAL_NOTARY_RESULT_PATH"
fi
