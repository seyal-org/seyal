#!/bin/sh
# usage: BIN=path/to/seyal-term OUT=dir capture.sh PREFIX   (PREFIX is "before" or "after")
# Renders fixtures with a private HOME and a neutral environment.
# SCENES accepts name:WxH pairs at scale 2, or "kinds" for all recording-based scenes.
set -e
here=$(cd "$(dirname "$0")" && pwd)
: "${BIN:?path to the seyal-term binary}" "${OUT:?output directory}"
capture_home=$(mktemp -d)
trap 'rm -rf "$capture_home"' EXIT
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
# The states scenes work in a small git repository (a branch, a long path) under the private home.
repo="$capture_home/code/example-project/crates/service-core/src/deeply/nested/module"
mkdir -p "$repo"
fixture_git() {
  env -i HOME="$capture_home" PATH=/usr/bin:/bin GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
    git -C "$capture_home/code/example-project" "$@"
}
fixture_git init -q -b feature/sidebar-rows
fixture_git -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m init
scenes="small-sidebar:1280x1100 small-rail:1280x1100 small-titlebar:1280x1100 big-sidebar:1280x1100 big-rail:1280x1100 big-titlebar:1280x1100"
[ "$1" = after ] && scenes="$scenes scroll-big-sidebar:1280x1100 scroll-big-rail:1280x1100 scroll-big-titlebar:1280x1100 narrow-small-sidebar:640x900 states-sidebar:1280x1100 states-sidebar-hover:1280x1100 states-titlebar:1280x1100 states-titlebar-hover:1280x1100"
if [ "${SCENES:-}" = kinds ]; then
  scenes=
  for template in "$here"/kind-*.tpl.json; do
    [ -f "$template" ] || { echo "Generate the kind scenes first with generate-scenes.py" >&2; exit 1; }
    scene=${template##*/}
    scenes="$scenes ${scene%.tpl.json}:1280x1100"
  done
elif [ -n "${SCENES:-}" ]; then
  scenes="$SCENES"
fi
status=0
for s in $scenes; do
  name=${s%%:*}; size=${s##*:}
  fx=${name#narrow-}
  png="$OUT/$1-$name.png"
  run="$capture_home/$fx.json"
  case "$fx" in
    kind-*) python3 "$here/generate-scenes.py" --prepare "$here/$fx.tpl.json" "$run" "$repo" "$png" ;;
    *) sed "s#OUT#$png#; s#REPO#$repo#g" "$here/$fx.tpl.json" > "$run" ;;
  esac
  if env -i HOME="$capture_home" PATH=/usr/bin:/bin SHELL=/bin/sh "$BIN" --snapshot "$png" --size "$size" --scale 2 --script "$run" > "$OUT/$1-$name.log" 2>&1 && [ -f "$png" ]; then
    echo "ok $1-$name"
  else
    echo "MISSING $1-$name (see $OUT/$1-$name.log)" >&2
    status=1
  fi
done
exit "$status"
