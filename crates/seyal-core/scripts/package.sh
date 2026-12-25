#!/bin/sh
# Builds the seyal-core release archive on its own: dist/seyal-core-<ver>-<os>-<arch>.tar.gz and a
# .sha256 beside it. The archive holds the binaries, SHA256SUMS of every file, VERSION and the
# SBOM.cdx.json, THIRD_PARTY_NOTICES.txt, PROVENANCE.json and the offline install.sh / uninstall.sh. Unsigned: signing and notarization are a release step.
#   package.sh [--bin-dir DIR] [--out DIR] [--version V]
# --bin-dir uses already built binaries instead of building. For a release they must have been
# built with SEYAL_CHANNEL=release: the channel is compiled in.
set -eu
# A distributable archive is the released install, not a development build.
export SEYAL_CHANNEL=release
here=$(cd "$(dirname "$0")/.." && pwd)
bin_dir=""; out="$here/dist"; ver=""
while [ $# -gt 0 ]; do
  case "$1" in
    --bin-dir) bin_dir=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    --version) ver=$2; shift 2 ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
done
[ -n "$ver" ] || ver=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -1)
os=$(uname -s | tr A-Z a-z); arch=$(uname -m)
if [ -z "$bin_dir" ]; then
  (cd "$here" && sh scripts/with-zig.sh cargo build --release --locked)
  bin_dir=$(cd "$here" && cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1\/release/p')
fi
sum() { if command -v shasum >/dev/null 2>&1; then shasum -a 256 "$@"; else sha256sum "$@"; fi; }
name="seyal-core-$ver-$os-$arch"
stage=$(mktemp -d)/$name
mkdir -p "$stage/bin" "$out"
for b in seyald seyalctl seyal-mcp; do
  [ -x "$bin_dir/$b" ] || { echo "missing binary $bin_dir/$b" >&2; exit 1; }
  cp "$bin_dir/$b" "$stage/bin/$b"
done
cp "$here/scripts/install.sh" "$here/scripts/uninstall.sh" "$stage/"
[ -f "$here/LICENSE" ] && cp "$here/LICENSE" "$stage/" || true
printf '%s\n' "$ver" > "$stage/VERSION"
# SBOM, third-party notices and provenance from the resolved dependency graph (offline).
python3 "$here/scripts/supply-chain.py" --out "$stage" --bin "$stage/bin/seyald" --bin "$stage/bin/seyalctl" --bin "$stage/bin/seyal-mcp" >&2
(cd "$stage" && sum bin/* install.sh uninstall.sh VERSION SBOM.cdx.json THIRD_PARTY_NOTICES.txt PROVENANCE.json > SHA256SUMS)
tar -C "$(dirname "$stage")" -czf "$out/$name.tar.gz" "$name"
(cd "$out" && sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "$out/$name.tar.gz"
