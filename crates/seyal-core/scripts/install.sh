#!/bin/sh
# Offline install of an unpacked seyal-core archive. It copies files under a prefix and links the
# commands; it never edits a shell profile, PATH, launch agents or any file outside the prefix.
#   install.sh [--prefix DIR] [--dry-run]       (default prefix: $HOME/.local)
# Layout: PREFIX/lib/crates/seyal-core/<version>/{bin/*,INSTALLED}, PREFIX/bin/<cmd> -> that version.
# A running seyald keeps running the old binary until it is restarted (seyald --stop --restart).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix="${HOME:?HOME is not set}/.local"; dry=0
while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) prefix=$2; shift 2 ;;
    --dry-run) dry=1; shift ;;
    *) echo "usage: install.sh [--prefix DIR] [--dry-run]" >&2; exit 2 ;;
  esac
done
case "$prefix" in /*) ;; *) echo "the prefix must be an absolute path" >&2; exit 2 ;; esac
sum() { if command -v shasum >/dev/null 2>&1; then shasum -a 256 "$@"; else sha256sum "$@"; fi; }
[ -f "$here/SHA256SUMS" ] && [ -f "$here/VERSION" ] || { echo "not an unpacked seyal-core archive" >&2; exit 1; }
# Verify every file against the list shipped with it before anything is written.
(cd "$here" && while read -r want file; do
  got=$(sum "$file" | cut -d' ' -f1)
  [ "$got" = "$want" ] || { echo "checksum mismatch: $file (nothing was installed)" >&2; exit 1; }
done < SHA256SUMS) || exit 1
ver=$(cat "$here/VERSION")
case "$ver" in *[!A-Za-z0-9._-]*|"") echo "bad VERSION" >&2; exit 1 ;; esac
dest="$prefix/lib/crates/seyal-core/$ver"
cmds="seyald seyalctl seyal-mcp"
if [ "$dry" = 1 ]; then
  echo "would copy bin/* to $dest/bin and link $cmds in $prefix/bin"
  echo "would not touch any shell profile or PATH"
  exit 0
fi
mkdir -p "$dest/bin" "$prefix/bin"
for c in $cmds; do
  cp "$here/bin/$c" "$dest/bin/$c.new" && chmod 755 "$dest/bin/$c.new" && mv -f "$dest/bin/$c.new" "$dest/bin/$c"
done
{ for c in $cmds; do echo "$dest/bin/$c"; done; for c in $cmds; do echo "$prefix/bin/$c"; done; } > "$dest/INSTALLED"
for c in $cmds; do
  link="$prefix/bin/$c"
  # Never replace something we did not install: a file or a link into another place stays.
  if [ -e "$link" ] || [ -L "$link" ]; then
    target=$(readlink "$link" 2>/dev/null || true)
    case "$target" in "$prefix/lib/crates/seyal-core/"*) ;; *) echo "kept existing $link (not ours); the new binary is at $dest/bin/$c" >&2; continue ;; esac
  fi
  ln -sfn "$dest/bin/$c" "$link.new.$$" && mv -f "$link.new.$$" "$link"
done
echo "installed seyal-core $ver under $prefix"
case ":$PATH:" in *":$prefix/bin:"*) ;; *) echo "note: $prefix/bin is not on PATH; add it yourself if you want the commands by name (no profile was changed)" ;; esac
echo "a running seyald keeps the old binary until restarted: seyald --stop --restart"
