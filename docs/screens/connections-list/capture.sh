#!/bin/sh
# The Connections list beside the sidebar: dark and light, a wide and a narrow window, the
# sidebar, the rail and a hidden sidebar. Synthetic hosts; a stand-in `ssh` that only waits, so
# no connection is made and a server can hold open panes.
#   ./docs/screens/connections-list/capture.sh [OUTDIR]     (SEYAL_TERM names the binary)
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
out="${1:-$root/docs/screens/connections-list}"
work=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/home" "$work/bin" "$out"
export HOME="$work/home"
printf '#!/bin/sh\necho "connected (stand-in)"\nsleep 300\n' > "$work/bin/ssh"
chmod +x "$work/bin/ssh"
export PATH="$work/bin:$PATH"
printf "PS1='shop\$ '\n" > "$HOME/.profile"
export SHELL=/bin/sh ENV="$HOME/.profile"
unset SEYAL_CONFIG SEYAL_SOCKET XDG_CONFIG_HOME SEYAL_SNAPSHOT_FONT

hosts='{"action":"host.add","params":{"label":"orders-db","host":"db.example.com","user":"ops","group":"Production","environment":"prod"}},
{"action":"host.add","params":{"label":"staging-web","host":"web.staging.example.com","user":"deploy","group":"Staging","environment":"staging"}},
{"action":"host.add","params":{"label":"build-runner","host":"build.example.com","user":"ci","group":"Build"}},
{"action":"host.add","params":{"label":"dev-box","host":"dev.example.com","user":"me","group":"Build"}}'
open='{"action":"tab.create","params":{"name":"orders","argv":["ssh","ops@db.example.com"]}},
{"action":"tab.create","params":{"name":"orders 2","argv":["ssh","ops@db.example.com"]}},
{"action":"tab.create","params":{"name":"web","argv":["ssh","deploy@web.staging.example.com"]}},{"wait_ms":1500}'
list='{"key":"Cmd+Shift+K"},{"wait_ms":700}'

# shot NAME APPEARANCE SIZE SETUP STEPS
shot() {
  cat > "$work/s.json" <<JSON
[ {"action":"settings.set","params":{"key":"ui.appearance","value":"$2"}},
  $hosts, $open, $4,
  $5 ]
JSON
  "$term" --snapshot "$out/$1-$2-$3.png" --size "$3" --scale 2 --script "$work/s.json" >/dev/null 2>&1 || echo "failed: $1 $2 $3" >&2
}
none='{"wait_ms":10}'
for a in dark light; do
  for size in 1280x760 760x520; do
    shot list "$a" "$size" "$none" "$list"
  done
  # The rail (a window under 1100 pt wide) and the middle card (the sidebar hidden).
  shot list-rail "$a" 900x640 "$none" "$list"
  shot list-hidden "$a" 1280x760 '{"action":"settings.set","params":{"key":"ui.sidebar","value":"hidden"}}' "$list"
  shot list-search "$a" 1280x760 "$none" "$list,{\"type\":\"text\",\"text\":\"staging\"},{\"wait_ms\":300}"
done
