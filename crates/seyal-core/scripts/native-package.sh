#!/bin/sh
# Native packages from an unpacked seyal-core archive (see package.sh): a macOS .pkg (pkgbuild) and
# a Debian .deb (built here with ar and tar, no dpkg needed). Both are unsigned: signing and
# notarization are a release step. Files go under /usr/local (pkg) or /usr (deb); the command links
# in bin/ point into lib/crates/seyal-core/<version>/. Removal: `dpkg -r seyal-core`, or for the .pkg run
# the installed lib/crates/seyal-core/<version>/uninstall.sh.
#   native-package.sh --archive-dir DIR --out DIR [--kind pkg|deb|all]
set -eu
dir=""; out=""; kind=all
while [ $# -gt 0 ]; do
  case "$1" in
    --archive-dir) dir=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    --kind) kind=$2; shift 2 ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
done
[ -f "$dir/VERSION" ] && [ -n "$out" ] || { echo "usage: native-package.sh --archive-dir DIR --out DIR [--kind pkg|deb|all]" >&2; exit 2; }
ver=$(cat "$dir/VERSION"); mkdir -p "$out"
layout() { # <root> <prefix inside root>
  r=$1; p=$2; d="$r$p/lib/crates/seyal-core/$ver"
  mkdir -p "$d/bin" "$r$p/bin"
  cp "$dir"/bin/* "$d/bin/"
  cp "$dir/VERSION" "$dir/uninstall.sh" "$d/"
  for f in SBOM.cdx.json THIRD_PARTY_NOTICES.txt PROVENANCE.json LICENSE; do [ -f "$dir/$f" ] && cp "$dir/$f" "$d/" || true; done
  { for c in seyald seyalctl seyal-mcp; do echo "$p/lib/crates/seyal-core/$ver/bin/$c"; done; } > "$d/INSTALLED"
  for c in seyald seyalctl seyal-mcp; do ln -sfn "$p/lib/crates/seyal-core/$ver/bin/$c" "$r$p/bin/$c"; done
}
made=""
if [ "$kind" = pkg ] || [ "$kind" = all ]; then
  if command -v pkgbuild >/dev/null 2>&1; then
    root=$(mktemp -d); layout "$root" /usr/local
    pkgbuild --root "$root" --identifier org.seyal.core --version "$ver" --install-location / "$out/seyal-core-$ver.pkg" >/dev/null
    made="$made $out/seyal-core-$ver.pkg"
  elif [ "$kind" = pkg ]; then echo "pkgbuild is not available on this host" >&2; exit 1; fi
fi
if [ "$kind" = deb ] || [ "$kind" = all ]; then
  case "$(uname -m)" in x86_64|amd64) arch=amd64 ;; aarch64|arm64) arch=arm64 ;; *) arch=all ;; esac
  work=$(mktemp -d); root="$work/data"; layout "$root" /usr
  mkdir -p "$work/control"
  size=$(du -sk "$root" | cut -f1)
  cat > "$work/control/control" <<CTL
Package: seyal-core
Version: $ver
Architecture: $arch
Maintainer: Seyal maintainers <noreply@example.invalid>
Installed-Size: $size
Section: utils
Priority: optional
Description: Seyal headless execution runtime
 seyald (daemon), seyalctl (command line) and seyal-mcp (agent adapter).
CTL
  # Remove the version directory's files on uninstall (links are part of the data and go with it).
  (cd "$work/control" && for f in *; do chmod 644 "$f"; done)
  # ustar only (dpkg rejects PAX extension headers such as macOS extended attributes), owned by root.
  mktar() { COPYFILE_DISABLE=1 tar --format=ustar --uid 0 --gid 0 -czf "$1" . 2>/dev/null || COPYFILE_DISABLE=1 tar --format=ustar --owner=0 --group=0 --numeric-owner -czf "$1" .; }
  (cd "$root" && mktar "$work/data.tar.gz")
  (cd "$work/control" && mktar "$work/control.tar.gz")
  printf '2.0\n' > "$work/debian-binary"
  rm -f "$out/seyal-core_${ver}_$arch.deb"
  (cd "$work" && ar rcS "$out/seyal-core_${ver}_$arch.deb" debian-binary control.tar.gz data.tar.gz)
  made="$made $out/seyal-core_${ver}_$arch.deb"
fi
for f in $made; do echo "$f"; done
