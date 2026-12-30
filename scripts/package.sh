#!/bin/sh
# Builds release archives per product, independently: dist/seyal-core-<ver>-<os>-<arch>.tar.gz and
# dist/seyal-term-<ver>-<os>-<arch>.tar.gz (+ .sha256). Unsigned; signing/notarization is a release step.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd); cd "$root"
# This target packages production. Beta uses the beta release workflow or a local beta bundle.
if [ "${SEYAL_CHANNEL:-}" = beta ]; then
  echo "For a local beta app, run make bundle CHANNEL=beta. The beta release workflow builds its ZIP." >&2
  exit 2
fi
export SEYAL_CHANNEL=release
os=$(uname -s | tr A-Z a-z); arch=$(uname -m); mkdir -p dist
build() { # <package> <bins...>
  pkg=$1; shift
  ver=$(sed -n 's/^version = "\(.*\)"/\1/p' "crates/$pkg/Cargo.toml" | head -1)
  sh crates/seyal-core/scripts/with-zig.sh cargo build --release --locked -p "$pkg"
  name="$pkg-$ver-$os-$arch"; stage=$(mktemp -d)/$name; mkdir -p "$stage"
  for b in "$@"; do cp "target/release/$b" "$stage/"; done
  if [ "$pkg" = seyal-term ]; then
    cp docs/term-product-README.md "$stage/README.md"
    cp crates/seyal-term/assets/process-marks/NOTICES.txt "$stage/PROCESS_MARK_NOTICES.txt"
  else
    cp README.md "$stage/README.md"
  fi
  cp LICENSE "$stage/LICENSE"
  python3 -I crates/seyal-core/scripts/supply-chain.py --engine-notices "$stage/ENGINE_NOTICES.txt"
  tar -C "$(dirname "$stage")" -czf "dist/$name.tar.gz" "$name"
  (cd dist && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
  echo "dist/$name.tar.gz"
}
build seyal-core seyald seyalctl seyal-mcp
build seyal-term seyal-term

# macOS: Seyal.app.zip (ad-hoc signed bundle) with its sha256.
if [ "$os" = darwin ]; then
  ver=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/seyal-term/Cargo.toml | head -1)
  sh crates/seyal-core/scripts/with-zig.sh sh -c 'cd "$0" && exec sh scripts/bundle-mac.sh target/Seyal.app' "$root"
  zip_name="Seyal-$ver-$os-$arch.app.zip"
  rm -f "dist/$zip_name"
  ditto -c -k --keepParent target/Seyal.app "dist/$zip_name"
  (cd dist && shasum -a 256 "$zip_name" > "$zip_name.sha256")
  echo "dist/$zip_name"
fi
sh scripts/check-independence.sh
