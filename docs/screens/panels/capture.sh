#!/bin/sh
# Regenerates the panel captures: ./docs/screens/panels/capture.sh (after cargo build --release -p seyal-term)
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
out="$root/docs/screens/panels"
# The resolved path, so the demo repository shows as ~/demo rather than a temporary path.
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
# A neutral home folder, so no account name appears in the sidebar.
mkdir -p "$work/home"
export HOME="$work/home"
printf "PS1='seyal\$ '\n" > "$HOME/.profile"
export SHELL=/bin/sh ENV="$HOME/.profile"
# Settings that would load the capturing machine's own config, font or socket.
unset SEYAL_CONFIG SEYAL_SOCKET XDG_CONFIG_HOME SEYAL_SNAPSHOT_FONT
repo="$HOME/demo"
mkdir -p "$repo/src" && cd "$repo"
git init -q -b main
printf 'fn main() {\n    println!("one");\n}\n' > main.rs
printf 'hello\n' > notes.txt
echo x > src/lib.rs
git add . && git -c user.name=demo -c user.email=demo@example.com commit -qm init
printf 'fn main() {\n    println!("two");\n    println!("three");\n}\n' > main.rs
echo "new file" > extra.txt
rm notes.txt
start() { printf '{"action":"agent.start","params":{"name":"deploy","kind":"custom","argv":["/bin/sh","-c","cd %s && sleep 60"]}},{"action":"agent.report","params":{"agent":"deploy","state":"%s","message":"Deploy to staging?","seq":1}},{"wait_ms":1200}' "$repo" "$1"; }
roots="{\"action\":\"files.roots\",\"params\":{\"set\":[\"$repo\"]}}"
cat > "$work/a.json" <<JSON
[ $roots, $(start working), {"key":"Cmd+Shift+G"}, {"key":"Down"}, {"wait_ms":400}, {"snapshot":"$out/changes-diff.png"} ]
JSON
cat > "$work/b.json" <<JSON
[ $roots, $(start blocked), {"key":"Cmd+Shift+O"}, {"key":"Down"}, {"key":"Down"}, {"snapshot":"$out/files.png"},
  {"key":"Cmd+Shift+G"}, {"key":"Down"}, {"key":"Enter"}, {"wait_ms":1500}, {"snapshot":"$out/diff-pager-pane.png"} ]
JSON
cat > "$work/c.json" <<JSON
[ $(start blocked),
  {"action":"agent.start","params":{"name":"tests","kind":"custom","argv":["/bin/sh","-c","printf 'Suite completed\\\\n'"]}},
  {"wait_ms":800}, {"key":"Bell"}, {"key":"Down"}, {"snapshot":"$out/bell.png"},
  {"key":"Escape"}, {"key":"Cmd+Shift+P"}, {"type":"text","text":"depl"}, {"snapshot":"$out/palette-tabs-agents.png"} ]
JSON
cat > "$work/d.json" <<JSON
[ {"action":"settings.set","params":{"key":"term.theme","value":"light"}},
  {"action":"settings.set","params":{"key":"ui.appearance","value":"light"}}, $(start blocked), {"snapshot":"$out/light.png"} ]
JSON
# Website: two shells in the demo repository and the Changes panel showing its diff.
site="$root/website/public/images/release-0-0-1-beta-6"
cmd() { printf '{"type":"text","session":"focused","text":"%s\\n"},{"wait_ms":400}' "$1"; }
cat > "$work/f.json" <<JSON
[ $roots, $(cmd "cd ~/demo; clear; git status --short"),
  {"action":"pane.split","params":{"dir":"right"}}, {"wait_ms":400},
  $(cmd "cd ~/demo; clear; git diff --stat"),
  {"key":"Cmd+Shift+G"}, {"key":"Down"}, {"wait_ms":600}, {"snapshot":"$site/workspace-and-changes.png"} ]
JSON
cat > "$work/e.json" <<JSON
[ $(start working), {"snapshot":"$out/narrow.png"} ]
JSON
"$term" --snapshot "$work/x.png" --size 1280x720 --scale 3 --script "$work/a.json"
"$term" --snapshot "$work/x.png" --size 1280x720 --scale 3 --script "$work/b.json"
"$term" --snapshot "$work/x.png" --size 1280x720 --scale 3 --script "$work/c.json"
"$term" --snapshot "$work/x.png" --size 1280x720 --scale 3 --script "$work/d.json"
"$term" --snapshot "$work/x.png" --size 640x500 --scale 3 --script "$work/e.json"
"$term" --snapshot "$work/x.png" --size 1280x720 --scale 3 --script "$work/f.json"
