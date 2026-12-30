#!/bin/sh
D="$(dirname "$0")"
# A run with a very long command line (the remote activity tests send multi-kilobyte arguments)
# is not logged: a long line is written in pieces and would interleave with the lines other
# tests read from this shared log.
line="$*"
[ "${#line}" -le 1000 ] && printf '%s\n' "$line" >> "$D/log"
PATH="$D:$PATH"
ctl=""; op=""; master=0; fwd=""; interactive=0
while [ $# -gt 0 ]; do
  case "$1" in
    --) shift; break;;
    -o) case "$2" in ControlPath=*) ctl="${2#ControlPath=}";; ControlMaster=yes) master=1;; esac; shift 2;;
    -O) op="$2"; shift 2;;
    -tt) interactive=1; shift;;
    -p|-i|-J) shift 2;;
    -L|-R|-D) fwd="$2"; shift 2;;
    *) shift;;
  esac
done
dest="$1"; shift
host="${dest#*@}"
case "$host" in
  denied.example) echo "$dest: Permission denied (publickey)." >&2; exit 255;;
  hostkey.example) echo "Host key verification failed." >&2; exit 255;;
  unknown.example) echo "No ED25519 host key is known for unknown.example and you have requested strict checking." >&2; echo "Host key verification failed." >&2; exit 255;;
  changed.example) echo "@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@" >&2; echo "Host key verification failed." >&2; exit 255;;
  weird.example) echo "something odd happened" >&2; exit 255;;
  down.example) echo "ssh: connect to host down.example port 22: Connection refused" >&2; exit 255;;
esac
if [ "$interactive" = 1 ] && [ $# -eq 0 ]; then
  printf 'ENV host=%s token_present=%s pane_present=%s session_present=%s cli_present=%s\n' "$host" "${SEYAL_TOKEN+x}" "${SEYAL_PANE_TOKEN+x}" "${SEYAL_SESSION+x}" "${SEYAL_CLI+x}" >> "$D/env-log"
  if [ "$host" = route-links.example ]; then
    cd "$D" || exit 1
    # Put the path-dependent link after the fixed rows, since it can wrap.
    printf '%s\n' '[Remote reference](./route-link.txt)' '[Web](https://example.test)' \
      "[Explicit local](file://$D/route-link.txt)" 'Route links ready'
  fi
  exec cat
fi
# `host_cancel.rs`: wait for `release.<host>` before the master is up (`slow.`), once it is up
# but ssh has not returned (`up.`), or while a forward opens (`fwd.`).
wait_release() {
  echo $$ > "$D/pid.$host"; n=0
  while [ ! -e "$D/release.$host" ] && [ $n -lt 500 ]; do sleep 0.02; n=$((n+1)); done
}
if [ -n "$op" ]; then
  case "$op" in
    check) case "$host" in probe.*) wait_release;; esac
      [ -e "$D/hang-$host" ] && exec sleep 12
      if mv "$D/$host.gate" "$D/$host.probing" 2>/dev/null; then
        n=0; while [ ! -e "$D/$host.release" ] && [ $n -lt 300 ]; do sleep 0.02; n=$((n+1)); done
        echo "Control socket connect($ctl): No such file or directory" >&2; exit 255
      fi
      [ -e "$ctl" ] && exit 0; echo "Control socket connect($ctl): No such file or directory" >&2; exit 255;;
    exit) rm -f "$ctl"; exit 0;;
    forward) [ -e "$ctl" ] || exit 255
      case "$host" in fwd.*) wait_release;; esac
      case "$host" in slow.*|up.*|fwd.*) echo "$host" >> "$D/forwards";; esac
      case "$fwd" in /*:/*) ln -sf "${fwd#*:}" "${fwd%%:*}";; esac; exit 0;;
    cancel) [ -e "$ctl" ] || exit 255; exit 0;;
  esac
fi
if [ "$master" = 1 ]; then
  case "$host" in slow.*) wait_release;; esac
  touch "$ctl"; echo "$ctl" > "$D/ctl.$host"
  case "$host" in up.*) wait_release;; esac; exit 0
fi
case "$host" in drop*.example) dropping=1;; *) dropping=0;; esac
if [ "$dropping" = 1 ]; then
  # The request reaches the far side and runs; the link dies before the answer comes back.
  sh -c "$1" >/dev/null 2>&1
  echo "client_loop: send disconnect: Broken pipe" >&2; exit 255
fi
# The remote shell reports a filesystem permission error (a non-255 exit) for any command it is
# asked to run: ssh connected fine, so this must not be mistaken for an ssh auth failure.
case "$host" in permfail.example) echo "cat: /x: Permission denied" >&2; exit 1;; esac
exec sh -c "$1"
