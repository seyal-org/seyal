#!/bin/sh
# Symlinks `seyal` (`seyal-dev` for a development build) to the bundle's seyal-term (which is
# also the CLI: --ctl, --mcp).
set -eu
cd "$(dirname "$0")/.."
. scripts/macos-channel.sh
macos_channel "${SEYAL_CHANNEL:-dev}"
app=${1:-target/$app_file}
bin=$(cd "$app/Contents/MacOS" && pwd)/seyal-term
[ -x "$bin" ] || { echo "no $bin; run 'make bundle' first" >&2; exit 1; }
dest=$HOME/.local/bin/$cli_name
printf 'Link %s -> %s? [y/N] ' "$dest" "$bin"; read a
case "$a" in y|Y|yes) ;; *) echo cancelled; exit 0 ;; esac
mkdir -p "$HOME/.local/bin"
ln -sfn "$bin" "$dest"
echo "linked $dest (usage: $cli_name --ctl actions.list); make sure ~/.local/bin is on PATH"
