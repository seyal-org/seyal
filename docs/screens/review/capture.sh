#!/bin/sh
# Regenerates the code review captures: ./docs/screens/review/capture.sh
# (after cargo build --release -p seyal-term). The repository, comments and agent are synthetic.
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
out="${SEYAL_SHOT_OUT:-$root/docs/screens/review}"
size="${SEYAL_SHOT_SIZE:-1280x720}"
scale="${SEYAL_SHOT_SCALE:-2}"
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

# The second round: the wide view (unified, split, narrow), the note on the send form, the
# Since sent view and the question before an undo.
wide() {
  appearance="$1"
  name="$2"
  shot_size="$3"
  repo="$HOME/demo"
  rm -rf "$repo" && mkdir -p "$repo/src" && cd "$repo"
  git init -q -b main
  printf 'fn total(items: &[u32]) -> u32 {\n    let mut sum = 0;\n    for item in items {\n        sum += item;\n    }\n    sum\n}\n\nfn mean(items: &[u32]) -> u32 {\n    total(items) / items.len() as u32\n}\n' > src/total.rs
  printf '# Totals\n\nAdds a list of numbers.\n' > README.md
  git add . && git -c user.name=demo -c user.email=demo@example.com commit -qm init
  printf 'fn total(items: &[u32]) -> u32 {\n    let mut sum = 0u32;\n    for item in items {\n        sum += *item;\n    }\n    sum\n}\n\nfn mean(items: &[u32]) -> u32 {\n    let count = items.len() as u32;\n    total(items) / count\n}\n' > src/total.rs
  printf '# Totals\n\nAdds and averages a list of numbers.\n' > README.md
  cd "$root"
  step='{"key":"Down"}'
  submit='{"key":"Tab"},{"key":"Tab"},{"key":"Enter"},{"wait_ms":300}'
  open='{"key":"Cmd+Shift+P"},{"type":"text","text":"Review Changes"},{"wait_ms":300},{"key":"Enter"},{"wait_ms":900},{"key":"]"}'
  agent="IFS= read -r line; cd ~/demo; sed 's|total(items) / count|total(items).checked_div(count).unwrap_or(0)|' src/total.rs > ~/edited && cat ~/edited > src/total.rs; while IFS= read -r line; do :; done"
  cat > "$work/wide.json" <<JSON
[ {"action":"settings.set","params":{"key":"ui.appearance","value":"$appearance"}},
  {"type":"text","session":"focused","text":"cd ~/demo; clear\n"}, {"wait_ms":600},
  {"action":"agent.start","params":{"name":"fixer","kind":"fake","argv":["/bin/sh","-c","$agent"]}},
  {"wait_ms":600}, {"key":"Changes"}, {"wait_ms":600}, $open,
  $step, $step, $step, {"key":"Enter"},
  {"type":"text","text":"Can this overflow? Use checked_add and keep the loop readable."}, $submit,
  $step, $step, $step, $step, $step, $step, $step, $step, $step, $step, {"key":"Enter"},
  {"type":"text","text":"Divide by zero when the list is empty."}, $submit,
JSON
  case "$name" in
    narrow) printf ' {"snapshot":"%s/wide-narrow-%s.png"} ]\n' "$out" "$appearance" >> "$work/wide.json" ;;
    *) cat >> "$work/wide.json" <<JSON
  {"snapshot":"$out/wide-unified-$appearance.png"},
  {"key":"u"}, {"snapshot":"$out/wide-split-$appearance.png"}, {"key":"u"},
  {"key":"s"}, {"wait_ms":400}, {"key":"Down"}, {"key":"Tab"},
  {"type":"text","text":"Please keep the behaviour for empty input."},
  {"snapshot":"$out/send-message-$appearance.png"},
  {"key":"Tab"}, {"key":"Tab"}, {"key":"Enter"}, {"wait_ms":1500},
  {"key":"v"}, {"wait_ms":900}, {"snapshot":"$out/since-sent-$appearance.png"},
  {"key":"Down"}, {"key":"Down"}, {"key":"Down"}, {"key":"r"}, {"wait_ms":300},
  {"snapshot":"$out/undo-confirm-$appearance.png"},
  {"key":"Escape"}, {"key":"Escape"}, {"snapshot":"$out/since-panel-$appearance.png"} ]
JSON
    ;;
  esac
  "$term" --snapshot "$work/last.png" --size "$shot_size" --scale "$scale" --script "$work/wide.json"
}

shot dark
shot light
wide dark wide 1440x900
wide light wide 1440x900
wide dark narrow 900x600
wide light narrow 900x600
