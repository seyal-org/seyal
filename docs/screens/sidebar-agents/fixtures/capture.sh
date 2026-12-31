#!/bin/sh
# usage: BIN=path/to/seyal-term OUT=dir capture.sh PREFIX   (PREFIX is "before" or "after")
# Renders every committed fixture with a private HOME and a neutral environment; nothing of the
# user's config or running Seyal is touched. Scenes: name:size (size is WxH at scale 2).
set -e
here=$(cd "$(dirname "$0")" && pwd)
: "${BIN:?path to the seyal-term binary}" "${OUT:?output directory}"
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
mkdir -p "$OUT"
# The states scenes work in a small git repository (a branch, a long path) under the private home.
repo="$home/code/example-project/crates/service-core/src/deeply/nested/module"
mkdir -p "$repo"
git -C "$home/code/example-project" init -q -b feature/sidebar-rows
git -C "$home/code/example-project" -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m init
scenes="small-sidebar:1280x1100 small-rail:1280x1100 small-titlebar:1280x1100 big-sidebar:1280x1100 big-rail:1280x1100 big-titlebar:1280x1100"
[ "$1" = after ] && scenes="$scenes scroll-big-sidebar:1280x1100 scroll-big-rail:1280x1100 scroll-big-titlebar:1280x1100 narrow-small-sidebar:640x900 states-sidebar:1280x1100 states-sidebar-hover:1280x1100 states-titlebar:1280x1100 states-titlebar-hover:1280x1100"
[ -n "$SCENES" ] && scenes="$SCENES"   # optional: only these name:size scenes
for s in $scenes; do
  name=${s%%:*}; size=${s##*:}
  fx=${name#narrow-}
  png="$OUT/$1-$name.png"
  sed "s#OUT#$png#; s#REPO#$repo#g" "$here/$fx.tpl.json" > "$home/run.json"
  env -i HOME="$home" PATH=/usr/bin:/bin SHELL=/bin/sh "$BIN" --snapshot "$png" --size "$size" --scale 2 --script "$home/run.json" >/dev/null 2>&1
  [ -f "$png" ] && echo "ok $1-$name" || echo "MISSING $1-$name"
done
