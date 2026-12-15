#!/bin/sh
# Removes what install.sh installed under a prefix: the command links that point into
# PREFIX/lib/seyal-core and the version directories. User data (settings, layout, work records)
# lives elsewhere and is left alone; this script never deletes it.
#   uninstall.sh [--prefix DIR] [--version V] [--dry-run]     (default: every installed version)
set -eu
prefix="${HOME:?HOME is not set}/.local"; only=""; dry=0
while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) prefix=$2; shift 2 ;;
    --version) only=$2; shift 2 ;;
    --dry-run) dry=1; shift ;;
    *) echo "usage: uninstall.sh [--prefix DIR] [--version V] [--dry-run]" >&2; exit 2 ;;
  esac
done
case "$prefix" in /*) ;; *) echo "the prefix must be an absolute path" >&2; exit 2 ;; esac
root="$prefix/lib/seyal-core"
[ -d "$root" ] || { echo "nothing installed under $prefix"; exit 0; }
act() { if [ "$dry" = 1 ]; then echo "would $*"; else "$@"; fi; }
for c in seyald seyalctl seyal-mcp; do
  link="$prefix/bin/$c"
  [ -L "$link" ] || continue
  target=$(readlink "$link")
  case "$target" in
    "$root/${only:-}"*) act rm -f "$link"; echo "removed $link" ;;
  esac
done
for d in "$root"/*; do
  [ -d "$d" ] || continue
  v=$(basename "$d")
  [ -z "$only" ] || [ "$v" = "$only" ] || continue
  # Only a directory this installer made (it has its INSTALLED list).
  [ -f "$d/INSTALLED" ] || { echo "kept $d (no INSTALLED list)" >&2; continue; }
  act rm -rf "$d"; echo "removed $d"
done
[ "$dry" = 1 ] || rmdir "$root" 2>/dev/null || true
echo "user data was not touched"
