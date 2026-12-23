#!/bin/sh
# Connections popover scenes (CONN-003): empty, many hosts, search and groups, at 1280x720
# logical pixels and scale 3. Run from anywhere after `cargo build --release -p seyal-term`.
# A private HOME, and an `ssh` stub for the panes the "many" scene opens to fill Recent: the
# fixture hosts are never contacted.
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home"
export HOME="$work/home"
printf "PS1='seyal\$ '\n" > "$HOME/.profile"
export SHELL=/bin/sh ENV="$HOME/.profile"
unset SEYAL_CONFIG SEYAL_SOCKET XDG_CONFIG_HOME SEYAL_SNAPSHOT_FONT
printf '#!/bin/sh\necho "(scene stub: no ssh runs)"\nexec sleep 600\n' > "$work/ssh"
chmod +x "$work/ssh"
export SEYAL_SSH="$work/ssh"
cd "$root"
for scene in empty many search groups transfer; do
  echo "== $scene"
  "$term" --snapshot "$work/last.png" --size 1280x720 --scale 3 \
    --script "docs/screens/connections/$scene.json"
done
