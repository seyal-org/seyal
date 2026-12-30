#!/bin/sh
# Regenerates every terminal capture in docs/screens at 3840x2160 (4K UHD): 1280x720 logical
# pixels at scale 3. Run from anywhere after `cargo build --release -p seyal-term`.
# A private HOME keeps the author's terminal config, fonts and account name out of the images.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
size="${SEYAL_SHOT_SIZE:-1280x720}"
scale="${SEYAL_SHOT_SCALE:-3}"
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home"
export HOME="$work/home"
# Neutral shell and prompt in every pane, login or not: no account or machine name.
printf "PS1='seyal\$ '\n" > "$HOME/.profile"
export SHELL=/bin/sh ENV="$HOME/.profile"
# Settings that would load the capturing machine's own config, font or socket.
unset SEYAL_CONFIG SEYAL_SOCKET XDG_CONFIG_HOME SEYAL_SNAPSHOT_FONT
cd "$root"
shot() { "$term" --snapshot "$work/last.png" --size "$size" --scale "$scale" --script "$1"; }
for script in scenes interactions session-switcher activity light-theme \
  keys-find keys-font keys-broadcast keys-tabs keys-links keys-move; do
  echo "== $script"
  shot "docs/screens/$script.json"
done
# The same window at a true 2x device scale (3840x2160 pixels).
"$term" --snapshot "$work/last.png" --size 1920x1080 --scale 2 --script docs/screens/hidpi.json
"$root/docs/screens/panels/capture.sh"
# The website's activity image is the activity scene.
cp docs/screens/26-activity-sidebar.png website/public/images/release-0-0-1-beta-6/agent-activity.png
