#!/bin/sh
# Regenerates the code review captures: ./docs/screens/review/capture.sh
# (after cargo build --release -p seyal-term -p seyal-core). The repository, comments and agent
# are synthetic. Pointer steps are in window points at the sizes below.
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
out="${SEYAL_SHOT_OUT:-$root/docs/screens/review}"
scale="${SEYAL_SHOT_SCALE:-2}"
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home" "$out"
export HOME="$work/home"
printf "PS1='seyal\$ '\n" > "$HOME/.profile"
export SHELL=/bin/sh ENV="$HOME/.profile"
unset SEYAL_CONFIG XDG_CONFIG_HOME SEYAL_SNAPSHOT_FONT
# The agent reaches this window's Core through this socket, to mark a comment fixed.
export SEYAL_SOCKET="$work/s.sock"
repo="$HOME/demo"

# Reads the review, marks the second comment fixed and rewrites a commented line.
cat > "$work/agent.sh" <<'AGENT'
IFS= read -r line
session=$(printf '%s' "$line" | sed -n 's/.*"session":"\([^"]*\)".*/\1/p')
cd "$1"
SEYAL_SOCKET="$2" "$SEYAL_CLI" review.fixed "{\"session\":\"$session\",\"ids\":[2]}" >/dev/null 2>&1
sed 's/let mut sum = 0u32;/let mut sum: u32 = 0;/' total.rs > ../edited && cat ../edited > total.rs
while IFS= read -r line; do :; done
AGENT

# A repository with three folders of same-named files.
skills() {
  rm -rf "$repo" && mkdir -p "$repo" && cd "$repo"
  git init -q -b main
  printf 'readme\n' > README.md
  git add . && git -c user.name=demo -c user.email=demo@example.com commit -qm init
  for d in .agents .claude .pi; do
    mkdir -p "$d/skills/gh-stack/references"
    printf -- '---\ndescription: Manages stacked changes\nmetadata:\n    version: 0.2.0\n---\n' > "$d/skills/gh-stack/SKILL.md"
    for f in commands stack-design troubleshooting; do printf 'a\nb\nc\n' > "$d/skills/gh-stack/references/$f.md"; done
  done
}

code() {
  rm -rf "$repo" && mkdir -p "$repo" && cd "$repo"
  git init -q -b main
  printf 'fn total(items: &[u32]) -> u32 {\n    let mut sum = 0;\n    for item in items {\n        sum += item;\n    }\n    sum\n}\n\nfn mean(items: &[u32]) -> u32 {\n    total(items) / items.len() as u32\n}\n' > total.rs
  git add . && git -c user.name=demo -c user.email=demo@example.com commit -qm init
  printf 'fn total(items: &[u32]) -> u32 {\n    let mut sum = 0u32;\n    for item in items {\n        sum += *item;\n    }\n    sum\n}\n\nfn mean(items: &[u32]) -> u32 {\n    let count = items.len() as u32;\n    total(items) / count\n}\n' > total.rs
}

# down x y, move x y, up x y: the button.
mouse() { printf '{"mouse":"%s","x":%s,"y":%s}' "$1" "$2" "$3"; }
click() { printf '%s,%s' "$(mouse down "$1" "$2")" "$(mouse up "$1" "$2")"; }
drag() { printf '%s,%s,%s' "$(mouse down "$1" "$2")" "$(mouse move "$3" "$4")" "$(mouse up "$3" "$4")"; }
words() { printf '{"type":"text","text":"%s"},{"wait_ms":200}' "$1"; }

# shot name appearance size steps
shot() {
  cd "$root"
  cat > "$work/s.json" <<JSON
[ {"action":"settings.set","params":{"key":"ui.appearance","value":"$2"}},
  {"type":"text","session":"focused","text":"cd ~/demo; clear\n"}, {"wait_ms":600},
  {"key":"Changes"}, {"wait_ms":900}, $4 ]
JSON
  "$term" --snapshot "$out/$1-$2.png" --size "$3" --scale "$scale" --script "$work/s.json"
}

agent="{\"action\":\"agent.start\",\"params\":{\"name\":\"claude\",\"kind\":\"fake\",\"cwd\":\"$repo\",\"argv\":[\"/bin/sh\",\"$work/agent.sh\",\"$repo\",\"$SEYAL_SOCKET\"]}},{\"wait_ms\":600}"
first="$(drag 1153 198 1200 251),$(words 'Can this overflow? Use checked_add.')"
both="$first,$(click 1351 385),{\"wait_ms\":400},$(drag 1153 436 1200 453),$(words 'Divide by zero when the list is empty.'),$(click 1351 587),{\"wait_ms\":400}"
sheet="$agent,$both,$(click 1390 875),{\"wait_ms\":600},$(words 'Fix these, keep the rest as it is.')"
sent="$sheet,$(click 1384 827),{\"wait_ms\":2500},{\"key\":\"Changes\"},{\"wait_ms\":300},{\"key\":\"Changes\"},{\"wait_ms\":1500}"
view='{"key":"Cmd+Shift+P"},{"type":"text","text":"Review Changes"},{"wait_ms":300},{"key":"Enter"},{"wait_ms":900}'
idle='{"wait_ms":100}'

for a in dark light; do
  skills; shot file-list "$a" 1440x900 "$idle"
  skills; shot file-open "$a" 1440x900 '{"key":"Enter"},{"wait_ms":300}'
  skills; shot narrow-list "$a" 900x600 "$idle"
  code; shot drag "$a" 1440x900 "$(mouse down 1153 198),$(mouse move 1200 251)"
  code; shot composer "$a" 1440x900 "$first"
  code; shot comments "$a" 1440x900 "$both"
  code; shot send-sheet "$a" 1440x900 "$sheet"
  code; shot after-send "$a" 1440x900 "$sent"
  code; shot comment-list "$a" 1440x900 "$sent,$(click 1166 874),{\"wait_ms\":200}"
  code; shot wide-composer "$a" 1440x900 "$view,$(drag 628 197 700 251),$(words 'Can this overflow? Use checked_add and keep the loop readable.')"
  code; shot wide-side-by-side "$a" 1440x900 "$view,{\"key\":\"u\"},$(drag 1010 215 700 251),$(words 'Prefer checked_add here.')"
  code; shot narrow-wide "$a" 900x600 "$view"
done
