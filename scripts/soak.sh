#!/bin/sh
# Soak / leak test for the headless service (seyald), in a private HOME and socket.
#   scripts/soak.sh             full: scenarios at SOAK_SCALE=10, the pane cycles, the 10-minute flood soak
#   scripts/soak.sh --smoke     smoke (~60 s): the scenarios at scale 1; the other phases are skipped
#   SOAK_PHASES=panes scripts/soak.sh   one phase only
# Phases (SOAK_PHASES, comma list; default `scenarios,panes,flood`, smoke `scenarios`):
#   scenarios  one run of each load scenario (examples/soak_load.rs: session churn, client
#              connect/disconnect and reconnect storms, event subscription churn with slow
#              consumers, job spool growth/compaction, agent hook storms, bulk transfers). Each
#              does a fixed amount of work (not a fixed time), twice: a warm-up round, then a
#              measured one. RSS, open FDs, threads and disk (state + runtime dirs) are read before
#              and after the measured round (after the service settles); growth over its budget
#              fails, and the numbers are printed either way. A leak repeats every round, so the
#              measured round shows it; one-off warm-up growth is not counted.
#   panes      SOAK_CYCLES times: open nine panes that each print 3000 lines, close them (#390; about
#              1 s per cycle). Resident memory is sampled every five cycles; fails when a
#              least-squares fit over the last half grows by more than PANE_SLOPE_KB per closed pane,
#              or when a session, pane, tab, descriptor or thread is left over.
#              The event log and allocator fill up over the first few hundred cycles, so a much
#              shorter run reads that as growth.
#   flood      PANES shells (half flood output continuously, half idle), one extra pane opened and
#              closed every SAMPLE seconds; fails when a least-squares fit over the steady part
#              (after the first quarter) shows unbounded growth: RSS slope > RSS_SLOPE_MB_MIN,
#              FD slope > FD_SLOPE_MIN, thread slope > THREAD_SLOPE_MIN.
# Budgets and their basis: docs/fuzzing.md (Soak). Env (all optional): SOAK_SCALE SOAK_PHASES
# SOAK_SCENARIOS SOAK_ARTIFACTS SOAK_DRIVER_SECS BUDGET_RSS_MB BUDGET_FDS BUDGET_THREADS
# BUDGET_DISK_MB BUDGET_RSS_PEAK_MB BUDGET_REFUSED_PCT, for panes: SOAK_CYCLES PANE_SLOPE_KB
# SOAK_PANES_OUT, and for flood: SOAK_SECS SOAK_PANES SOAK_SAMPLE RSS_SLOPE_MB_MIN FD_SLOPE_MIN
# THREAD_SLOPE_MIN SOAK_OUT
set -eu
cd "$(dirname "$0")/.."
smoke=0; [ "${1:-}" = "--smoke" ] && smoke=1
SECS=${SOAK_SECS:-600}; [ "$smoke" = 1 ] && SECS=${SOAK_SECS:-60}
PANES=${SOAK_PANES:-8}; SAMPLE=${SOAK_SAMPLE:-10}
if [ "$smoke" = 1 ]; then phases=${SOAK_PHASES:-scenarios}; scale=${SOAK_SCALE:-1}
else phases=${SOAK_PHASES:-scenarios,panes,flood}; scale=${SOAK_SCALE:-10}; fi
scenarios=${SOAK_SCENARIOS:-session-churn client-churn event-churn job-spool hook-storm bulk restart}
DRIVER_SECS=${SOAK_DRIVER_SECS:-$((120 * scale + 120))}
BUDGET_RSS_MB=${BUDGET_RSS_MB:-24}; BUDGET_FDS=${BUDGET_FDS:-8}; BUDGET_THREADS=${BUDGET_THREADS:-8}
# Linux (docs/fuzzing.md, "Linux soak"): glibc gives each of the ~400 threads that abandoned long
# polls pile up a malloc arena, which reads as +31 MB RSS; MALLOC_ARENA_MAX=2 removes it (+13 MB, as
# on macOS).
[ "$(uname -s)" = Linux ] && export MALLOC_ARENA_MAX=${MALLOC_ARENA_MAX:-2}
BUDGET_DISK_MB=${BUDGET_DISK_MB:-72}; BUDGET_RSS_PEAK_MB=${BUDGET_RSS_PEAK_MB:-64}; BUDGET_REFUSED_PCT=${BUDGET_REFUSED_PCT:-5}
export RSS_SLOPE_MB_MIN=${RSS_SLOPE_MB_MIN:-2} FD_SLOPE_MIN=${FD_SLOPE_MIN:-0.2} THREAD_SLOPE_MIN=${THREAD_SLOPE_MIN:-0.2}
CYCLES=${SOAK_CYCLES:-1100}; export PANE_SLOPE_KB=${PANE_SLOPE_KB:-0.5}
[ "$smoke" = 1 ] && SAMPLE=${SOAK_SAMPLE:-5}
has_phase() { case ",$phases," in *",$1,"*) return 0 ;; *) return 1 ;; esac; }

# Always run the build: a no-op when current, and the only way a stale binary is never measured.
target=${CARGO_TARGET_DIR:-$PWD/target}; case $target in /*) ;; *) target=$PWD/$target ;; esac
export CARGO_TARGET_DIR=$target
sh crates/seyal-core/scripts/with-zig.sh sh -c 'cd "$0" && cargo build --release --locked -p seyal-core --bins --example soak_load' "$PWD"
bin=$target/release
root=$(mktemp -d "${TMPDIR:-/tmp}/soak.XXXXXX")
out=${SOAK_OUT:-$root/samples.csv}
mkdir -p "$root/h" "$root/run" "$root/state"; : >"$root/h/.zshrc" # no zsh first-run questions
chmod 700 "$root" "$root/run"
export HOME="$root/h" XDG_RUNTIME_DIR="$root/run" XDG_STATE_HOME="$root/state" \
    SEYAL_STATE_DIR="$root/state" SEYAL_SOCKET="$root/run/core.sock"
rc=0; art=${SOAK_ARTIFACTS:-$target/soak-artifacts}
pid=
ctl() { "$bin/seyalctl" "$@"; }
# Starts the service on the private socket and waits (bounded) until it answers.
start_daemon() {
    "$bin/seyald" "$SEYAL_SOCKET" >>"$root/seyald.log" 2>&1 &
    pid=$!
    i=0; until ctl --json core.info >/dev/null 2>&1; do
        i=$((i+1)); [ $i -lt 150 ] || { echo "seyald did not start"; cat "$root/seyald.log"; exit 1; }
        kill -0 "$pid" 2>/dev/null || { echo "seyald exited at start"; cat "$root/seyald.log"; exit 1; }
        sleep 0.2
    done
}
# One cleanup, on EXIT only; INT and TERM turn into an exit with their conventional status, so
# an interrupted soak is never reported as a pass and the cleanup does not run twice.
cleanup() {
    st=$?
    trap - EXIT
    [ -z "$pid" ] || { kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; }
    kill $(jobs -p) 2>/dev/null || true
    # A failed soak leaves its evidence: the service log and every sample, where the next run
    # (or the person debugging) can read them.
    if [ "$rc" != 0 ] || [ "$st" != 0 ] || [ -f "$root/failed" ]; then
        mkdir -p "$art"; cp "$root/seyald.log" "$root"/*.csv "$art"/ 2>/dev/null || true
        echo "soak artifacts: $art"
    fi
    rm -rf "$root"
    [ "$st" != 0 ] || [ "$rc" = 0 ] || st=1
    exit "$st"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
start_daemon


nfds() { if [ -d /proc/$pid/fd ]; then ls /proc/$pid/fd | wc -l; else lsof -p "$pid" 2>/dev/null | tail -n +2 | wc -l; fi; }
nthreads() { if [ -r /proc/$pid/status ]; then sed -n 's/^Threads:[[:space:]]*//p' /proc/$pid/status; else ps -M -p "$pid" | tail -n +2 | wc -l; fi; }
ndisk_kb() { du -sk "$root/run" "$root/state" 2>/dev/null | awk '{ s += $1 } END { print s + 0 }'; }
# rss_kb fds threads disk_kb
# A dead service reads as zeros (and fails the liveness checks), never as an empty field.
snap() {
    r=$(ps -o rss= -p "$pid" 2>/dev/null | tr -d ' '); f=$(nfds | tr -d ' '); t=$(nthreads | tr -d ' ')
    echo "${r:-0} ${f:-0} ${t:-0} $(ndisk_kb)"
}
nsessions() { ctl --json session.list 2>/dev/null | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)))' 2>/dev/null || echo 0; }
# Waits (bounded) until the descriptor and thread counts stop changing: closed sessions and
# dropped connections are reaped by the service on its own schedule.
settle() {
    last=; i=0
    while [ $i -lt 60 ]; do
        cur="$(nfds | tr -d ' ') $(nthreads | tr -d ' ')"
        [ "$cur" = "$last" ] && [ $i -gt 3 ] && return 0
        last=$cur; i=$((i+1)); sleep 0.5
    done
}
# Runs a command and kills it when it takes longer than $1 seconds (a hang is a failure).
with_deadline() {
    secs=$1; shift
    "$@" & dp=$!
    ( sleep "$secs"; kill "$dp" 2>/dev/null ) >/dev/null 2>&1 & wd=$!
    r=0; wait "$dp" || r=$?
    kill "$wd" 2>/dev/null || true; wait "$wd" 2>/dev/null || true
    return "$r"
}

# A measured line: before, after and peak of the four quantities, checked against the budgets.
# All failing quantities are named, not only the last. Sizes are in KB (nothing under 1 MB is
# rounded away).
report() { # name b_rss a_rss p_rss b_fd a_fd p_fd b_th a_th p_th b_dk a_dk p_dk summary
    n=$1; verdict=
    d_rss=$(($3 - $2)); pk_rss=$(($4 - $2)); d_fd=$(($6 - $5)); d_th=$(($9 - $8))
    [ "$d_rss" -gt $((BUDGET_RSS_MB * 1024)) ] && verdict="$verdict rss"
    [ "$pk_rss" -gt $((BUDGET_RSS_PEAK_MB * 1024)) ] && verdict="$verdict rss-peak"
    [ "$d_fd" -gt "$BUDGET_FDS" ] && verdict="$verdict fds"
    [ "$d_th" -gt "$BUDGET_THREADS" ] && verdict="$verdict threads"
    [ "${13}" -gt $((BUDGET_DISK_MB * 1024)) ] && verdict="$verdict disk"
    ops=$(echo "${14}" | sed -n 's/.*ops=\([0-9]*\).*/\1/p'); refused=$(echo "${14}" | sed -n 's/.*refused=\([0-9]*\).*/\1/p')
    if [ -n "$ops" ] && [ "$ops" -gt 0 ] && [ $((refused * 100)) -gt $((ops * BUDGET_REFUSED_PCT)) ]; then verdict="$verdict refused($refused/$ops)"; fi
    label=${verdict:+FAIL$verdict}; label=${label:-ok}
    printf '%-13s rss %6d -> %6d KB (%+d, peak %+d)  fds %3d -> %3d (%+d, peak %d)  threads %3d -> %3d (%+d, peak %d)  disk %6d -> %6d KB (peak %d)  %s  [%s]\n' \
        "$n" "$2" "$3" "$d_rss" "$pk_rss" "$5" "$6" "$d_fd" "$7" "$8" "$9" "$d_th" "${10}" "${11}" "${12}" "${13}" "$label" "${14}"
    echo "$n,$2,$3,$4,$5,$6,$7,$8,$9,${10},${11},${12},${13}" >> "$root/scenarios.csv"
    [ -z "$verdict" ] || { touch "$root/failed"; rc=1; }
}

# The service stopped and started again on the state it left (cold restore), several times, with
# live panes and a job: panes and sessions come back, the process does not accumulate descriptors
# or threads from one start to the next, and the state directory does not grow with every start.
restart_round() {
    for k in 1 2 3; do ctl --json pane.new '{"argv":["/bin/sh","-c","sleep 100000"]}' >/dev/null; done
    ctl --json job.start '{"argv":["/bin/sh","-c","echo hi"],"retain_secs":3600}' >/dev/null
    first=; cycles=4; c=0; want=; wantj=
    while [ $c -lt $cycles ]; do
        c=$((c+1))
        kill -TERM "$pid"; i=0
        while kill -0 "$pid" 2>/dev/null; do
            i=$((i+1)); [ $i -lt 150 ] || { echo "FAIL restart: seyald did not stop within 30 s of SIGTERM"; kill -KILL "$pid"; touch "$root/failed"; rc=1; return; }
            sleep 0.2
        done
        wait "$pid" 2>/dev/null || true
        start_daemon
        i=0; n=0
        while [ $i -lt 100 ]; do
            n=$(nsessions)
            [ "$n" -ge 3 ] && { [ -z "$want" ] || [ "$n" = "$want" ]; } && break; i=$((i+1)); sleep 0.2
        done
        # The three panes made here (and any left by earlier scenarios) come back, and the same
        # number every time.
        [ "$n" -ge 3 ] && { [ -z "$want" ] || [ "$n" = "$want" ]; } || { echo "FAIL restart $c: $n sessions came back (first start: ${want:-none}, at least 3 expected)"; touch "$root/failed"; rc=1; return; }
        want=$n
        jobs_n=$(ctl --json job.list 2>/dev/null | python3 -I -c 'import json,sys; print(len(json.load(sys.stdin)))' 2>/dev/null || echo 0)
        { [ "$jobs_n" -ge 1 ] && { [ -z "$wantj" ] || [ "$jobs_n" = "$wantj" ]; }; } || { echo "FAIL restart $c: $jobs_n jobs came back (first start: ${wantj:-none}, at least 1 expected)"; touch "$root/failed"; rc=1; return; }
        wantj=$jobs_n
        settle
        [ "$c" = 1 ] && { set -- $(snap); first="$1 $2 $3 $4"; files1=$(find "$root/run" "$root/state" -type f | wc -l); }
    done
    set -- $first; b_rss=$1; b_fd=$2; b_th=$3; b_dk=$4
    set -- $(snap)
    files2=$(find "$root/run" "$root/state" -type f | wc -l)
    report restart "$b_rss" "$1" "$1" "$b_fd" "$2" "$2" "$b_th" "$3" "$3" "$b_dk" "$4" "$4" \
        "scenario=restart ops=$cycles refused=0 files=$files1->$files2"
    # Backups and set-aside copies must not pile up with every start.
    if [ $((files2 - files1)) -gt 4 ]; then echo "FAIL restart: state files grew $files1 -> $files2 over $cycles starts"; touch "$root/failed"; rc=1; fi
}

if has_phase scenarios; then
    echo "scenarios (scale $scale; budgets over the measured round: rss +${BUDGET_RSS_MB} MB after, +${BUDGET_RSS_PEAK_MB} MB peak, fds +${BUDGET_FDS}, threads +${BUDGET_THREADS}, disk peak ${BUDGET_DISK_MB} MB, refused <= ${BUDGET_REFUSED_PCT}% of calls)"
    echo "scenario,rss_kb_before,rss_kb_after,rss_kb_peak,fds_before,fds_after,fds_peak,threads_before,threads_after,threads_peak,disk_kb_before,disk_kb_after,disk_kb_peak" > "$root/scenarios.csv"
    for sc in $scenarios; do
        kill -0 "$pid" 2>/dev/null || { echo "FAIL: seyald died before $sc"; cat "$root/seyald.log"; rc=1; break; }
        if [ "$sc" = restart ]; then restart_round; continue; fi
        drv() { "$bin/examples/soak_load" "$sc" --socket "$SEYAL_SOCKET" --scale "$scale"; }
        out_w=$(with_deadline "$DRIVER_SECS" drv 2>&1) || { echo "FAIL $sc (warm-up round): $out_w"; touch "$root/failed"; rc=1; continue; }
        settle; set -- $(snap); b_rss=$1; b_fd=$2; b_th=$3; b_dk=$4
        # The measured round runs in the background and is sampled every 0.5 s for its peaks.
        drv >"$root/round.out" 2>&1 & dp=$!
        p_rss=$b_rss; p_dk=$b_dk; p_fd=$b_fd; p_th=$b_th; ticks=0; timed_out=0
        while kill -0 "$dp" 2>/dev/null; do
            set -- $(snap)
            [ "$1" -gt "$p_rss" ] && p_rss=$1; [ "$2" -gt "$p_fd" ] && p_fd=$2
            [ "$3" -gt "$p_th" ] && p_th=$3; [ "$4" -gt "$p_dk" ] && p_dk=$4
            ticks=$((ticks+1))
            if [ "$ticks" -gt $((DRIVER_SECS * 2)) ]; then kill "$dp" 2>/dev/null || true; timed_out=1; break; fi
            sleep 0.5
        done
        rr=0; wait "$dp" 2>/dev/null || rr=$?
        out_m=$(cat "$root/round.out")
        if [ "$rr" != 0 ] || [ "$timed_out" = 1 ]; then echo "FAIL $sc (measured round, exit $rr, timed out: $timed_out): $out_m"; touch "$root/failed"; rc=1; continue; fi
        settle; set -- $(snap)
        report "$sc" "$b_rss" "$1" "$p_rss" "$b_fd" "$2" "$p_fd" "$b_th" "$3" "$p_th" "$b_dk" "$4" "$p_dk" "$out_m"
    done
    kill -0 "$pid" 2>/dev/null || { echo "FAIL: seyald died during the scenarios"; rc=1; }
    [ "$rc" = 0 ] || [ "$phases" != "scenarios" ] || exit "$rc"
fi

if has_phase panes; then
    kill -0 "$pid" 2>/dev/null || { echo "FAIL: seyald is not running before the pane cycles"; exit 1; }
    samples=${SOAK_PANES_OUT:-$root/pane-cycles.csv}
    settle; set -- $(snap); b_fd=$2; b_th=$3; b_se=$(nsessions)
    panes_rc=0
    with_deadline $((CYCLES * 20 + 120)) "$bin/examples/soak_load" pane-cycles --socket "$SEYAL_SOCKET" \
        --pid "$pid" --cycles "$CYCLES" --out "$samples" || panes_rc=$?
    [ "$panes_rc" = 0 ] || { echo "FAIL panes: driver exit $panes_rc"; rc=1; }
    # Closed panes keep their sessions for the undo window (10 s by default).
    sleep 12; settle; set -- $(snap)
    # The driver leaves one pane open on purpose; its descriptors are inside the budgets.
    a_se=$(nsessions)
    echo "panes: sessions $b_se -> $a_se fds $b_fd -> $2 threads $b_th -> $3 disk $4 KB"
    [ "$a_se" -gt 0 ] && [ "$a_se" -le $((b_se + 1)) ] || { echo "FAIL panes: closed sessions are still listed (or none answered)"; rc=1; }
    [ $(($2 - b_fd)) -le "$BUDGET_FDS" ] || { echo "FAIL panes: descriptors left open"; rc=1; }
    [ $(($3 - b_th)) -le "$BUDGET_THREADS" ] || { echo "FAIL panes: threads left running"; rc=1; }
    python3 -I - "$samples" <<'PY' || rc=1
import csv, os, sys
rows = [{k: int(v) for k, v in r.items()} for r in csv.DictReader(open(sys.argv[1]))]
half = rows[len(rows) // 2:]          # the event log and the allocator fill up during the first half
if len(half) < 3:
    sys.exit("FAIL panes: too few samples for a fit")
panes = [r["cycle"] * 9 for r in half]
rss = [r["rss_kb"] for r in half]
mx, my = sum(panes) / len(half), sum(rss) / len(half)
slope = sum((x - mx) * (y - my) for x, y in zip(panes, rss)) / sum((x - mx) ** 2 for x in panes)
limit = float(os.environ["PANE_SLOPE_KB"])
left = {k: (rows[0][k], rows[-1][k]) for k in ("panes", "tabs") if rows[-1][k] > rows[0][k]}
bad = slope > limit or bool(left)
print(f"panes: cycles={rows[-1]['cycle']} rss first={rows[0]['rss_kb']} KB half={half[0]['rss_kb']} KB "
      f"last={rows[-1]['rss_kb']} KB; last half {slope:+.3f} KB per closed pane (limit {limit})"
      f"{f' grew: {left}' if left else ''} {'FAIL' if bad else 'ok'}")
sys.exit(1 if bad else 0)
PY
fi
has_phase flood || exit "$rc"


new_pane() { # <shell command> -> session id
    params=$(python3 -I -c 'import json,sys; print(json.dumps({"argv": ["/bin/sh", "-c", sys.argv[1]]}))' "$1")
    ctl --json session.create "$params" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["session"])'
}
n=0
while [ $n -lt "$PANES" ]; do
    if [ $((n % 2)) -eq 0 ]; then
        new_pane 'while :; do echo flood flood flood flood flood flood flood flood flood flood flood flood flood flood flood; done' >/dev/null
    else
        new_pane 'sleep 100000' >/dev/null
    fi
    n=$((n+1))
done

echo "t,rss_kb,fds,threads" > "$out"
start=$(date +%s); churn=
while :; do
    now=$(date +%s); t=$((now - start))
    kill -0 "$pid" 2>/dev/null || { echo "FAIL: seyald died at ${t}s"; cat "$root/seyald.log"; exit 1; }
    echo "$t,$(ps -o rss= -p "$pid" | tr -d ' '),$(nfds | tr -d ' '),$(nthreads | tr -d ' ')" >> "$out"
    [ "$t" -ge "$SECS" ] && break
    # churn: open one pane and close the previous one (leaks of fds/threads show up as a slope)
    new=$(new_pane 'sleep 100000')
    [ -n "$churn" ] && ctl session.close "{\"session\":\"$churn\"}" >/dev/null
    churn=$new
    sleep "$SAMPLE"
done

flood_rc=0
python3 -I - "$out" <<'PY' || flood_rc=$?
import csv, os, sys
rows = list(csv.DictReader(open(sys.argv[1])))
skip = max(1, len(rows) // 4)          # warm-up: first quarter is ignored
steady = rows[skip:]
def slope(col, scale):                 # least-squares slope, units per minute
    xs = [float(r["t"]) / 60 for r in steady]
    ys = [float(r[col]) / scale for r in steady]
    n = len(xs); mx = sum(xs) / n; my = sum(ys) / n
    den = sum((x - mx) ** 2 for x in xs)
    return 0.0 if den == 0 else sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / den
limits = {"rss_kb": (1024, float(os.environ["RSS_SLOPE_MB_MIN"]), "MB/min"),
          "fds": (1, float(os.environ["FD_SLOPE_MIN"]), "fds/min"),
          "threads": (1, float(os.environ["THREAD_SLOPE_MIN"]), "threads/min")}
bad = False
first, last = rows[0], rows[-1]
print(f"samples={len(rows)} duration={last['t']}s (fit over last {len(steady)})")
for col, (scale, limit, unit) in limits.items():
    s = slope(col, scale)
    peak = max(float(r[col]) for r in rows) / scale
    verdict = "FAIL" if s > limit else "ok"
    bad |= s > limit
    print(f"{col.replace('_kb', '_mb'):8} start={float(first[col])/scale:.1f} end={float(last[col])/scale:.1f} peak={peak:.1f} slope={s:+.3f} {unit} (limit {limit}) {verdict}")
sys.exit(1 if bad else 0)
PY
[ "$flood_rc" = 0 ] || rc=1
exit "$rc"
