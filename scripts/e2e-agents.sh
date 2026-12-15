#!/bin/sh
# End-to-end agent lifecycle check against an isolated daemon, driven only through the CLI.
#   start A (stand-in) -> from A's pane `agent start --tab` makes B -> hand over A->B -> B reports
#   -> close B -> rearrange panes; layout and agent state are asserted after every step.
# Set SEYAL_E2E_SHOT=out.png to also capture `ui.screenshot` from a running window service
# (needs an unlocked display and SEYAL_SOCKET pointing at that window; skipped otherwise).
# Needs python3. Uses release binaries from `cargo build --release`.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
bin="$here/target/release"
[ -x "$bin/seyald" ] && [ -x "$bin/seyalctl" ] || { echo "build first: cargo build --release -p seyal-core" >&2; exit 2; }
work=$(mktemp -d "${TMPDIR:-/tmp}/e2e-agents.XXXXXX")
trap 'kill "$dpid" 2>/dev/null || true; rm -rf "$work"' EXIT INT TERM
chmod 700 "$work"
export HOME="$work/home" SEYAL_SOCKET="$work/core.sock" SEYAL_CLI="$bin/seyalctl"
mkdir -p "$HOME"
"$bin/seyald" "$SEYAL_SOCKET" >"$work/daemon.log" 2>&1 &
dpid=$!
i=0; while [ ! -S "$SEYAL_SOCKET" ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i+1)); done
ctl() { "$bin/seyalctl" --json "$@"; }
py() { code=$1; shift; python3 -c "import json,sys; d=json.load(sys.stdin); $code" "$@"; }
ok() { printf 'ok   %s\n' "$1"; }
die() { printf 'FAIL %s\n' "$1" >&2; exit 1; }
wait_for() { # description, command that succeeds when satisfied
  n=0; until eval "$2" >/dev/null 2>&1; do n=$((n+1)); [ $n -gt 200 ] && die "timed out: $1"; sleep 0.1; done; ok "$1"; }

STANDIN='printf "TOK=%s\n" "$SEYAL_PANE_TOKEN"; echo standin-ready; while IFS= read -r l; do echo "got: $l"; done'
ws=$(ctl workspace.create '{"name":"e2e"}' | py 'print(d["workspace"])')

# A, started by a person in its own tab.
a=$(ctl agent.start "{\"name\":\"a\",\"kind\":\"standin\",\"argv\":[\"/bin/sh\",\"-c\",$(python3 -c 'import json,sys;print(json.dumps(sys.argv[1]))' "$STANDIN")],\"placement\":\"tab\",\"workspace\":\"$ws\"}")
pa=$(echo "$a" | py 'print(d["pane"])')
wait_for "a is idle" "ctl agent.get '{\"agent\":\"a\"}' | py 'sys.exit(0 if d[\"state\"]==\"idle\" and \"standin-ready\" in d[\"text\"] else 1)'"
ta=$(ctl agent.get '{"agent":"a"}' | py 'import re; print(re.search(r"TOK=(\S+)", d["text"]).group(1))')
[ "$(echo "$a" | py 'print(d["tab"]["name"])')" = a ] && ok "tab is named after the agent" || die "tab name" || die "tab is named after the agent"

# From A's pane (only its own token): start B in a new tab.
as_a() { SEYAL_PANE="$pa" SEYAL_PANE_TOKEN="$ta" "$bin/seyalctl" --json "$@"; }
b=$(as_a agent start --kind standin --tab --prompt hello -- /bin/sh -c "$STANDIN")
[ "$(echo "$b" | py 'print(d["parent"])')" = a ] && ok "B is A's child" || die "B parent" || die "B is A's child"
bn=$(echo "$b" | py 'print(d["agent"])')
wait_for "B got the first prompt" "ctl agent.get '{\"agent\":\"$bn\"}' | py 'sys.exit(0 if \"got: hello\" in d[\"text\"] else 1)'"
tb=$(ctl agent.get "{\"agent\":\"$bn\"}" | py 'import re; print(re.search(r"TOK=(\S+)", d["text"]).group(1))')
pb=$(echo "$b" | py 'print(d["pane"])')

# Hand over A -> B.
secret=$(printf 'abcdefghijklmnop%s' 012345)   # built at run time: no secret-looking literal in the repo
h=$(as_a agent handover --to "$bn" --task "count the files" --notes "token=$secret")
t=$(echo "$h" | py 'print(d["task"])')
wait_for "handover delivered" "ctl agent.handovers '{\"task\":\"$t\"}' | py 'sys.exit(0 if d[\"delivery\"]==\"delivered\" else 1)'"
ctl agent.get "{\"agent\":\"$bn\"}" | py 'sys.exit(1 if sys.argv[1] in d["text"] else 0)' "$secret" && ok "no secret reached B" || die "secret reached B"
SEYAL_PANE="$pb" SEYAL_PANE_TOKEN="$tb" "$bin/seyalctl" agent result --task "$t" "12 files" >/dev/null
ctl agent.handovers "{\"task\":\"$t\"}" | py 'sys.exit(0 if d["status"]=="result_ready" and d["result"]["text"]=="12 files" else 1)' && ok "result returned to A" || die "result returned to A"

# A pane tool may not reach beyond its subtree.
if SEYAL_PANE="$pb" SEYAL_PANE_TOKEN="$tb" "$bin/seyalctl" agent close a --yes >/dev/null 2>&1; then die "B closed A"; else ok "B cannot close A"; fi

# Rearrange: two more agents auto-placed beside A make a grid in A's tab; layout still has every agent.
for n in c d; do ctl agent.start "{\"name\":\"$n\",\"kind\":\"standin\",\"argv\":[\"/bin/sh\",\"-c\",\"echo standin-ready; cat\"],\"placement\":\"auto\",\"anchor\":\"$pa\"}" >/dev/null; done
tab=$(ctl agent.get '{"agent":"a"}' | py 'print(d["tab"]["id"])')
ctl layout.rects "{\"tab\":\"$tab\",\"cols\":160,\"rows\":50}" | py 'sys.exit(0 if len(d)==3 and all(r["rect"][2] <= 0.51 or r["rect"][3] <= 0.51 for r in d) else 1)' && ok "three panes share A's tab" || die "three panes share A's tab"
ctl pane.swap "{\"a\":\"$pa\",\"b\":\"$(ctl agent.get '{"agent":"c"}' | py 'print(d["pane"])')\"}" >/dev/null
ctl agent.list | py 'sys.exit(0 if all(x["tab"] for x in d) and {"a","c","d",sys.argv[1]} <= {x["agent"] for x in d} else 1)' "$bn" && ok "swap kept every agent in a tab" || die "swap kept every agent in a tab"

# Close B: record and pane go, A is untouched.
ctl agent.close "{\"agent\":\"$bn\"}" | py 'sys.exit(0 if d["mode"]=="close" else 1)' && ok "B closed" || die "B closed"
ctl agent.list | py 'sys.exit(1 if any(x["agent"]==sys.argv[1] for x in d) else 0)' "$bn" && ok "no record of B" || die "B still listed"
ctl agent.get '{"agent":"a"}' | py 'sys.exit(0 if d["state"] in ("idle","working") else 1)' && ok "A still alive" || die "A still alive"

if [ -n "${SEYAL_E2E_SHOT:-}" ]; then
  if ctl ui.screenshot "{\"path\":\"$SEYAL_E2E_SHOT\"}" >/dev/null 2>&1; then ok "screenshot $SEYAL_E2E_SHOT"; else echo "skip screenshot: no window service answered (display locked or none running)"; fi
fi
echo "e2e-agents: all steps passed"
