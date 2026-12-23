#!/bin/sh
# Connections popover scenes (CONN-003, CONN-010): empty, many hosts, search, groups and keys, at 1280x720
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
# The keys scene: throwaway keys made in the private HOME, one of them loaded into a private agent.
mkdir -p "$HOME/.ssh"
ssh-keygen -q -t ed25519 -N "" -C "" -f "$HOME/.ssh/id_ed25519"
ssh-keygen -q -t ed25519 -N "scene-only" -C "" -f "$HOME/.ssh/deploy_ed25519"
ssh-keygen -q -t rsa -b 3072 -N "" -C "" -f "$HOME/.ssh/legacy_rsa"
eval "$(ssh-agent -s -a "$work/agent.sock")" >/dev/null
trap 'kill "$SSH_AGENT_PID" 2>/dev/null; rm -rf "$work"' EXIT
ssh-add -q "$HOME/.ssh/id_ed25519" 2>/dev/null
cd "$root"
for scene in empty many search groups keys; do
  echo "== $scene"
  "$term" --snapshot "$work/last.png" --size 1280x720 --scale 3 \
    --script "docs/screens/connections/$scene.json"
done
