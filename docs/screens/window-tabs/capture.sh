#!/bin/sh
# Connections and Review as tabs of the window, beside ordinary tabs: dark and light, a wide and a
# narrow window, the tabs in the sidebar and on top. Synthetic hosts, repository and comment.
#   ./docs/screens/window-tabs/capture.sh [OUTDIR]     (SEYAL_TERM names the binary)
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
out="${1:-$root/docs/screens/window-tabs}"
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home" "$out"
export HOME="$work/home"
printf "PS1='seyal\$ '\n" > "$HOME/.profile"
export SHELL=/bin/sh ENV="$HOME/.profile"
unset SEYAL_CONFIG SEYAL_SOCKET XDG_CONFIG_HOME SEYAL_SNAPSHOT_FONT
repo="$HOME/shop"
rm -rf "$repo" && mkdir -p "$repo" && cd "$repo"
git init -q -b main
printf 'fn total(items: &[u32]) -> u32 {\n    let mut sum = 0;\n    for item in items {\n        sum += item;\n    }\n    sum\n}\n' > total.rs
printf 'notes\n' > notes.md
git add . && git -c user.name=demo -c user.email=demo@example.com commit -qm init
printf 'fn total(items: &[u32]) -> u32 {\n    let mut sum = 0u32;\n    for item in items {\n        sum += *item;\n    }\n    sum\n}\n' > total.rs
printf 'notes\nmore notes\n' > notes.md
printf 'fn refund() {}\n' > refund.rs
cd "$root"

hosts='{"action":"host.add","params":{"label":"alpha-db","host":"10.0.4.21","user":"ops","group":"Production","environment":"prod"}},
{"action":"host.add","params":{"label":"beta-api","host":"10.0.4.31","user":"ops","group":"Production"}},
{"action":"host.add","params":{"label":"build-runner","host":"build.example.com","user":"ci","group":"Build"}}'
tabs='{"action":"tab.create","params":{"name":"api","cwd":"$repo","argv":["/bin/sh","-c","echo api; sleep 300"]}},
{"action":"tab.create","params":{"name":"tests","cwd":"$repo","argv":["/bin/sh","-c","echo tests; sleep 300"]}}'
many='{"action":"tab.create","params":{"name":"logs","cwd":"$repo","argv":["/bin/sh","-c","sleep 300"]}},{"action":"tab.create","params":{"name":"build","cwd":"$repo","argv":["/bin/sh","-c","sleep 300"]}},{"action":"tab.create","params":{"name":"deploy","cwd":"$repo","argv":["/bin/sh","-c","sleep 300"]}},{"action":"tab.create","params":{"name":"web","cwd":"$repo","argv":["/bin/sh","-c","sleep 300"]}}'
tabs=$(printf '%s' "$tabs" | sed "s|\$repo|$repo|g")
many=$(printf '%s' "$many" | sed "s|\$repo|$repo|g")
open_connections='{"action":"connections.show","params":{"view":"manage"}},{"wait_ms":700}'
open_review='{"key":"Changes"},{"wait_ms":900},{"key":"Cmd+Shift+P"},{"type":"text","text":"Review Changes"},{"wait_ms":300},{"key":"Enter"},{"wait_ms":900}'
draft='{"key":"Down"},{"key":"Down"},{"key":"Enter"},{"type":"text","text":"Also refuse when it is already refunded."},{"wait_ms":300}'
draft2='{"key":"Down"},{"key":"Enter"},{"type":"text","text":"Half written, not sent."},{"wait_ms":300}'
commented="$draft,{\"edit_key\":\"Cmd+Enter\"},{\"wait_ms\":500}"

# shot NAME APPEARANCE SIZE TABS(sidebar|titlebar) STEPS
shot() {
  cat > "$work/s.json" <<JSON
[ {"action":"settings.set","params":{"key":"ui.appearance","value":"$2"}},
  {"action":"settings.set","params":{"key":"ui.tabs","value":"$4"}},
  $hosts, $tabs,
  {"type":"text","session":"focused","text":"cd ~/shop; clear\n"}, {"wait_ms":500},
  $5 ]
JSON
  "$term" --snapshot "$out/$1-$2-$3-$4.png" --size "$3" --scale 2 --script "$work/s.json" >/dev/null 2>&1 || echo "failed: $1 $2 $3 $4" >&2
}
for a in dark light; do
  for size in 1280x760 760x520; do
    for tabsat in sidebar titlebar; do
      shot connections "$a" "$size" "$tabsat" "$open_connections,{\"snapshot\":\"$out/connections-$a-$size-$tabsat.png\"}"
      shot review "$a" "$size" "$tabsat" "$open_review,$commented,{\"snapshot\":\"$out/review-$a-$size-$tabsat.png\"}"
      shot both "$a" "$size" "$tabsat" "$open_review,$commented,$draft2,$open_connections,{\"snapshot\":\"$out/both-$a-$size-$tabsat.png\"}"
    done
  done
done

# The hover card of a window tab, and "N more" with a window tab in the list.
for a in dark light; do
  shot hover-sidebar "$a" 1280x760 sidebar "$open_connections,{\"mouse\":\"move\",\"x\":66,\"y\":285},{\"wait_ms\":300},{\"hints_elapse\":true},{\"snapshot\":\"$out/hover-sidebar-$a-1280x760-sidebar.png\"}"
  shot hover-top "$a" 1280x760 titlebar "$open_review,$commented,$open_connections,{\"mouse\":\"move\",\"x\":835,\"y\":27},{\"wait_ms\":300},{\"hints_elapse\":true},{\"snapshot\":\"$out/hover-top-$a-1280x760-titlebar.png\"}"
  shot more "$a" 760x520 titlebar "$many,$open_review,$commented,$open_connections,{\"mouse\":\"down\",\"x\":631,\"y\":27},{\"mouse\":\"up\",\"x\":631,\"y\":27},{\"wait_ms\":500},{\"wait_ms\":300},{\"snapshot\":\"$out/more-$a-760x520-titlebar.png\"}"
done
