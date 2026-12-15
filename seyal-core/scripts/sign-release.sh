#!/bin/sh
# Writes and signs a release manifest for archives built by package.sh.
#   sign-release.sh --key SSH_PRIVATE_KEY --channel stable|preview --state-schema N --out DIR archive.tar.gz...
# Produces DIR/manifest.json and DIR/manifest.json.sig (OpenSSH signature, namespace seyal-release).
# The matching public key goes, out of band, into the allowed_signers file users pin.
set -eu
key=""; channel=stable; schema=""; out="."
while [ $# -gt 0 ]; do
  case "$1" in
    --key) key=$2; shift 2 ;;
    --channel) channel=$2; shift 2 ;;
    --state-schema) schema=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    --) shift; break ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) break ;;
  esac
done
[ -n "$key" ] && [ -n "$schema" ] && [ $# -gt 0 ] || { echo "usage: sign-release.sh --key K --channel C --state-schema N --out DIR archive..." >&2; exit 2; }
case "$channel" in stable|preview) ;; *) echo "channel is stable or preview" >&2; exit 2 ;; esac
sum() { if command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1"; else sha256sum "$1"; fi | cut -d' ' -f1; }
first=$(basename "$1"); ver=$(echo "$first" | sed -n 's/^seyal-core-\([0-9][0-9.]*\)-.*/\1/p')
[ -n "$ver" ] || { echo "cannot read a version from $first" >&2; exit 2; }
mkdir -p "$out"
{
  printf '{"version":"%s","channel":"%s","state_schema":%s,"files":[' "$ver" "$channel" "$schema"
  sep=""
  for f in "$@"; do
    printf '%s{"name":"%s","sha256":"%s","size":%s}' "$sep" "$(basename "$f")" "$(sum "$f")" "$(wc -c < "$f" | tr -d ' ')"
    sep=","
  done
  printf ']}\n'
} > "$out/manifest.json"
rm -f "$out/manifest.json.sig"
ssh-keygen -Y sign -f "$key" -n seyal-release "$out/manifest.json" >/dev/null
echo "$out/manifest.json"
