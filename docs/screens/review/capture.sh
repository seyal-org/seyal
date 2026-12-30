#!/bin/sh
# Regenerates the code review captures: ./docs/screens/review/capture.sh
# (after cargo build --release -p seyal-term). The repository, comments and agent are synthetic.
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
out="${SEYAL_SHOT_OUT:-$root/docs/screens/review}"
size="${SEYAL_SHOT_SIZE:-1280x720}"
scale="${SEYAL_SHOT_SCALE:-3}"
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home" "$out"
export HOME="$work/home"
printf "PS1='seyal\$ '\n" > "$HOME/.profile"
export SHELL=/bin/sh ENV="$HOME/.profile"
unset SEYAL_CONFIG SEYAL_SOCKET XDG_CONFIG_HOME SEYAL_SNAPSHOT_FONT

shot() {
  appearance="$1"
  repo="$HOME/demo"
  rm -rf "$repo" && mkdir -p "$repo" && cd "$repo"
  git init -q -b main
  printf 'fn total(items: &[u32]) -> u32 {\n    let mut sum = 0;\n    for item in items {\n        sum += item;\n    }\n    sum\n}\n' > total.rs
  git add . && git -c user.name=demo -c user.email=demo@example.com commit -qm init
  printf 'fn total(items: &[u32]) -> u32 {\n    let mut sum = 0u32;\n    for item in items {\n        sum += *item;\n    }\n    sum\n}\n' > total.rs
  cd "$root"
  step='{"key":"Down"}'
  submit='{"key":"Tab"},{"key":"Tab"},{"key":"Enter"},{"wait_ms":300}'
  cat > "$work/review.json" <<JSON
[ {"action":"settings.set","params":{"key":"ui.appearance","value":"$appearance"}},
  {"type":"text","session":"focused","text":"cd ~/demo; clear\n"}, {"wait_ms":600},
  {"action":"agent.start","params":{"name":"fixer","kind":"fake","argv":["/bin/sh","-c","while IFS= read -r line; do :; done"]}},
  {"wait_ms":600}, {"key":"Changes"}, {"wait_ms":600}, {"key":"Down"}, {"key":"m"},
  $step, $step, $step, {"key":"Enter"},
  {"type":"text","text":"Can this overflow? Use checked_add."}, $submit,
  $step, $step, $step, {"key":"Enter"},
  {"type":"text","text":"The explicit dereference is not needed."}, $submit,
  {"snapshot":"$out/diff-comments-$appearance.png"},
  {"key":"l"}, {"snapshot":"$out/comment-list-$appearance.png"},
  {"key":"s"}, {"wait_ms":400}, {"key":"Down"}, {"snapshot":"$out/send-form-$appearance.png"} ]
JSON
  "$term" --snapshot "$work/last.png" --size "$size" --scale "$scale" --script "$work/review.json"
}

shot dark
shot light
