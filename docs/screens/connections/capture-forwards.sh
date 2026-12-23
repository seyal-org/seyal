#!/bin/sh
# Forwards view scenes (CONN-005): every state of the Forwards view, the host list with a forward
# count, and the Add Forward form, at 1280x720 logical pixels and scale 3. Run from anywhere after
# `cargo build --release -p seyal-term`. A private HOME, and an `ssh` stand-in that plays only the
# local control connection (start, check, forward, cancel, exit): no host is contacted and no
# port is bound.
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
cat > "$work/ssh" <<'STUB'
#!/bin/sh
ctl=""; op=""; master=0
while [ $# -gt 0 ]; do
  case "$1" in
    --) break;;
    -o) case "$2" in ControlPath=*) ctl="${2#ControlPath=}";; ControlMaster=yes) master=1;; esac; shift 2;;
    -O) op="$2"; shift 2;;
    -p|-i|-J|-L|-R|-D) shift 2;;
    *) shift;;
  esac
done
case "$op" in
  check) [ -e "$ctl" ] && exit 0; exit 255;;
  exit) rm -f "$ctl"; exit 0;;
  forward|cancel) [ -e "$ctl" ] && exit 0; exit 255;;
esac
if [ "$master" = 1 ]; then : > "$ctl"; exit 0; fi
echo "(scene stub: no ssh runs)"; exec sleep 600
STUB
chmod +x "$work/ssh"
export SEYAL_SSH="$work/ssh"
cd "$root"
for scene in forwards forwards-hosts forwards-empty forwards-offline forwards-add; do
  echo "== $scene"
  "$term" --snapshot "$work/last.png" --size 1280x720 --scale 3 \
    --script "docs/screens/connections/$scene.json"
done
