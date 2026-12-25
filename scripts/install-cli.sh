#!/bin/sh
# Symlinks `seyal` (`seyal-dev` for a development build) to the bundle's seyal-term (which is
# also the CLI: --ctl, --mcp).
set -eu
cd "$(dirname "$0")/.."
case "${SEYAL_CHANNEL:-dev}" in
    release) link=seyal; default_app=target/Seyal.app ;;
    *) link=seyal-dev; default_app=target/Seyal-Dev.app ;;
esac
app=${1:-$default_app}
bin=$(cd "$app/Contents/MacOS" && pwd)/seyal-term
[ -x "$bin" ] || { echo "no $bin; run 'make bundle' first" >&2; exit 1; }
dest=$HOME/.local/bin/$link
printf 'Link %s -> %s? [y/N] ' "$dest" "$bin"; read a
case "$a" in y|Y|yes) ;; *) echo cancelled; exit 0 ;; esac
mkdir -p "$HOME/.local/bin"
ln -sfn "$bin" "$dest"
echo "linked $dest (usage: $link --ctl actions.list); make sure ~/.local/bin is on PATH"
