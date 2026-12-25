#!/bin/sh
# Repeatable local performance baseline (F03). Expensive: NOT part of `make check`/`make test`.
#   scripts/perf-baseline.sh [options] pty|gpu|rss|all
#     --tree DIR       checkout to build and measure (default: this repository). Use a separate
#                      worktree per revision so each keeps its own target/ directory.
#     --runs N         independent runs per measurement (default 3, minimum 3 for a baseline)
#     --out DIR        raw results (default: <tree>/target/perf/<sha>-<time>)
#     --timeout-secs N PTY workload bound (default 120, the bound used by `seyal-term --bench`)
#     --max-busy PCT   wait for CPU use below PCT percent before each run (default 15)
#     --no-build       reuse the existing release build
# pty: the 200,000,000-byte PTY flood alone (seyal-core example pty_flood; no GPU).
# gpu: `seyal-term --bench` (needs a hardware adapter; its own PTY phase is reported separately).
# rss: seyald start, then resident memory when ready and after 5 s idle (no GPU, no window).
# Exit status: 0 all runs ok, 1 a build or run failed, 2 bad usage. Details: docs/baseline-perf.md.
set -u
here=$(cd "$(dirname "$0")/.." && pwd)
tree=$here runs=3 out= timeout=120 busy=15 build=1 kind=
while [ $# -gt 0 ]; do
    case $1 in
        --tree) tree=$(cd "$2" && pwd) || exit 2; shift 2 ;;
        --runs) runs=$2; shift 2 ;;
        --out) out=$2; shift 2 ;;
        --timeout-secs) timeout=$2; shift 2 ;;
        --max-busy) busy=$2; shift 2 ;;
        --no-build) build=0; shift ;;
        pty | gpu | rss | all) kind=$1; shift ;;
        *) echo "usage: scripts/perf-baseline.sh [--tree DIR] [--runs N] [--out DIR] [--timeout-secs N] [--max-busy PCT] [--no-build] pty|gpu|rss|all" >&2; exit 2 ;;
    esac
done
[ -n "$kind" ] || { echo "perf-baseline: name a measurement: pty, gpu, rss or all" >&2; exit 2; }
for pair in runs:$runs timeout-secs:$timeout max-busy:$busy; do
    case ${pair#*:} in '' | *[!0-9]*) echo "perf-baseline: --${pair%%:*} must be a non-negative integer" >&2; exit 2 ;; esac
done
[ "$runs" -ge 1 ] || { echo "perf-baseline: --runs must be a positive integer" >&2; exit 2; }
# An older revision checked out inside this repository would inherit this checkout's cargo config,
# and with it this checkout's engine, while being recorded as the old commit. Refuse that.
case $tree/ in
    "$here"/?*)
        [ -f "$tree/.cargo/config.toml" ] || [ ! -f "$here/.cargo/config.toml" ] || {
            echo "perf-baseline: $tree has no cargo config of its own and sits inside $here, so it would be built with this checkout's engine. Check it out outside the repository." >&2
            exit 2
        } ;;
esac

fail=0
die() { echo "perf-baseline: $*" >&2; exit 1; }

# Pinned toolchain: the checkout's own file, else this repository's (so an older revision is
# built with the same compiler). RUSTUP_TOOLCHAIN overrides rust-toolchain.toml, so set it.
pin=$tree/rust-toolchain.toml
[ -f "$pin" ] || pin=$here/rust-toolchain.toml
chan=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$pin")
[ -n "$chan" ] || die "no channel in $pin"
RUSTUP_TOOLCHAIN=$chan
export RUSTUP_TOOLCHAIN
sha=$(git -C "$tree" rev-parse --short=12 HEAD) || die "$tree is not a git checkout"
[ -n "$out" ] || out=$tree/target/perf/$sha-$(date +%Y%m%dT%H%M%S)
mkdir -p "$out" || die "cannot create $out"
bin=$tree/target/release
# Each revision's engine needs the Zig that revision pins, so its own script is used.
zigsh=$here/crates/seyal-core/scripts/with-zig.sh
for own in "$tree/crates/seyal-core/scripts/with-zig.sh" "$tree/seyal-core/scripts/with-zig.sh"; do
    [ ! -f "$own" ] || { zigsh=$own; break; }
done
withzig() { sh "$zigsh" "$@"; }
copied=none

# Build (locked) the products and, if the revision lacks it, the PTY example from this repo.
if [ "$build" = 1 ]; then
    if [ -d "$tree/crates/seyal-core" ]; then
        core_dir=crates/seyal-core
    else
        core_dir=seyal-core
    fi
    if [ ! -f "$tree/$core_dir/examples/pty_flood.rs" ]; then
        mkdir -p "$tree/$core_dir/examples"
        cp "$here/crates/seyal-core/examples/pty_flood.rs" "$tree/$core_dir/examples/" || die "cannot copy the PTY example"
        copied="$core_dir/examples/pty_flood.rs copied untracked from $(git -C "$here" rev-parse --short=12 HEAD)"
        echo "perf-baseline: copied $core_dir/examples/pty_flood.rs into $tree (untracked; the revision is unchanged)"
    fi
    # The engine this revision names in its own cargo config.
    if [ -f "$tree/$core_dir/scripts/engine-source.sh" ]; then
        withzig sh scripts/engine-source.sh || die "cannot prepare the engine source in $tree"
    fi
    echo "perf-baseline: building $sha with rustc $chan (log: $out/build.log)"
    # with-zig.sh re-enters its own directory, so pass the tree explicitly.
    withzig sh -c 'cd "$1" && cargo build --release --locked --workspace && cargo build --release --locked -p seyal-core --example pty_flood' _ "$tree" >"$out/build.log" 2>&1 \
        || { tail -25 "$out/build.log" >&2; die "build failed: cd $tree && cargo build --release --locked --workspace (toolchain $chan; full log $out/build.log). Not evidence of an implementation regression until the error is read."; }
fi

{
    echo "date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "commit=$(git -C "$tree" rev-parse HEAD)"
    echo "tree_dirty=$(git -C "$tree" status --porcelain --untracked-files=no | wc -l | tr -d ' ') tracked changes"
    echo "cargo_lock_sha256=$(shasum -a 256 "$tree/Cargo.lock" | cut -d' ' -f1)"
    echo "profile=release (cargo build --release --locked; no custom [profile.release])"
    rustc -Vv | sed 's/^/rustc: /'; cargo -V | sed 's/^/cargo: /'
    echo "zig=$(withzig zig version 2>/dev/null | tail -1)"
    echo "pty_example=$copied"
    echo "uname=$(uname -srm)"
    if [ "$(uname -s)" = Darwin ]; then
        echo "macos=$(sw_vers -productVersion) cpu=$(sysctl -n machdep.cpu.brand_string) ncpu=$(sysctl -n hw.ncpu) mem_bytes=$(sysctl -n hw.memsize)"
        pmset -g batt 2>/dev/null | head -1 | sed 's/^/power: /'
        pmset -g 2>/dev/null | grep -i lowpowermode | sed 's/^/power: /'
    fi
    echo "runs=$runs timeout_s=$timeout max_busy_pct=$busy"
} >"$out/env.txt"

# CPU use right now (percent); empty if it cannot be measured.
busy_now() {
    if [ "$(uname -s)" = Darwin ]; then
        top -l 2 -s 1 -n 0 | sed -n '/CPU usage/h;${g;s/.* \([0-9.]*\)% idle.*/\1/p;}' | awk '{printf "%.0f\n", 100-$1}'
    fi
}
# Waits (up to 5 min) for a quiet machine; records the load. Sets quiet=1, 0, or na (not measurable on this OS).
wait_quiet() {
    quiet=0; waited=0
    while :; do
        b=$(busy_now); [ -n "$b" ] || { quiet=na; break; }
        [ "$b" -le "$busy" ] && { quiet=1; break; }
        [ "$waited" -ge 300 ] && break
        sleep 10; waited=$((waited + 10))
    done
    load="cpu_busy_pct=${b:-na} loadavg=$(uptime | sed 's/.*load averages*: //') waited_s=$waited quiet=$quiet"
    [ "$quiet" = 0 ] && echo "perf-baseline: WARNING machine stayed busy ($load); sample tagged noisy" >&2
}

# Private HOME/state/socket so nothing touches the owner's running app.
priv=$(mktemp -d "${TMPDIR:-/tmp}/spf.XXXXXX") || die "mktemp failed"
trap 'rm -rf "$priv"' EXIT
trap 'exit 130' INT TERM
mkdir -p "$priv/h" "$priv/s" && chmod 700 "$priv" "$priv/s"
penv() {
    (
        export HOME="$priv/h" XDG_CONFIG_HOME="$priv/h/.config" XDG_DATA_HOME="$priv/h/.local/share" \
            XDG_STATE_HOME="$priv/h/.local/state" XDG_RUNTIME_DIR="$priv/s" SEYAL_STATE_DIR="$priv/st" \
            SEYAL_SOCKET="$priv/s/core.sock"
        "$@"
    )
}

run_kind() { # name, command...
    name=$1; shift
    i=1
    while [ "$i" -le "$runs" ]; do
        wait_quiet
        f=$out/$name-$i.txt
        echo "load: $load" >"$f"
        penv "$@" >>"$f" 2>"$f.err"; rc=$?
        echo "rc=$rc" >>"$f"
        if [ "$rc" -ne 0 ]; then
            fail=1
            echo "perf-baseline: $name run $i FAILED (exit $rc): $* ; see $f and $f.err" >&2
            sed 's/^/    /' "$f.err" | tail -5 >&2
        fi
        echo "perf-baseline: $name run $i done ($load)"
        i=$((i + 1))
    done
}

# One RSS sample: start seyald, wait until it answers, read RSS, idle 5 s, read again, stop.
rss_once() {
    "$bin/seyald" "$SEYAL_SOCKET" >/dev/null 2>&1 &
    pid=$!
    n=0
    until "$bin/seyald" --status "$SEYAL_SOCKET" >/dev/null 2>&1; do
        n=$((n + 1)); [ $n -gt 600 ] && { echo "seyald not ready after 30 s" >&2; kill $pid 2>/dev/null; return 1; }
        kill -0 $pid 2>/dev/null || { echo "seyald exited during start" >&2; return 1; }
        sleep 0.05
    done
    echo "rss_ready_kib=$(ps -o rss= -p $pid | tr -d ' ')"
    cpu0=$(ps -o time= -p $pid | tr -d ' ')
    sleep 5
    echo "rss_idle_5s_kib=$(ps -o rss= -p $pid | tr -d ' ')"
    echo "cputime_start=$cpu0 cputime_after_idle=$(ps -o time= -p $pid | tr -d ' ')"
    "$bin/seyald" --stop "$SEYAL_SOCKET" >/dev/null 2>&1
    wait $pid
}

case $kind in pty | all) run_kind pty "$bin/examples/pty_flood" --timeout-secs "$timeout" ;; esac
case $kind in gpu | all) run_kind gpu "$bin/seyal-term" --bench ;; esac
case $kind in rss | all) run_kind rss rss_once ;; esac

# Summary: n, mean, min, max and sample standard deviation per numeric key, plus raw values.
stats() { # name key
    cat "$out/$1"-[0-9]*.txt 2>/dev/null | sed -n "s/^$2=\\(-\\{0,1\\}[0-9][0-9.]*\\)\$/\\1/p" | awk -v k="$2" '
        { v[NR]=$1; s+=$1; if (NR==1||$1<mn) mn=$1; if (NR==1||$1>mx) mx=$1 }
        END { if (!NR) exit; m=s/NR; for (i=1;i<=NR;i++) d+=(v[i]-m)^2; sd=(NR>1)?sqrt(d/(NR-1)):0;
              l=""; for (i=1;i<=NR;i++) l=l (i>1?", ":"") v[i];
              printf "| %s | %d | %.2f | %.2f | %.2f | %.2f | %s |\n", k, NR, m, mn, mx, sd, l }'
}
{
    echo "# perf-baseline $sha ($(date -u +%Y-%m-%dT%H:%M:%SZ))"
    echo; sed 's/^/    /' "$out/env.txt"; echo
    echo "| metric | n | mean | min | max | stdev | samples |"; echo "|---|---|---|---|---|---|---|"
    for k in marker_visible_ms drain_exit_ms throughput_mib_s; do stats pty $k; done
    for k in startup_ms frame_cpu_ms_mean frame_row_build_upload_ms_mean frame_encode_submit_ms_mean gpu_submit_to_completion_ms_mean ui_cpu_overhead_ms ui_completed_overhead_ms pty_throughput_mib_s idle_cpu_percent rss_peak_mib; do stats gpu $k; done
    for k in rss_ready_kib rss_idle_5s_kib; do stats rss $k; done
    echo; echo "status/stage per run:"; grep -H "^status=\|^last_stage=\|^rc=\|^load:\|^adapter_\|^hardware_gpu" "$out"/*-[0-9]*.txt | sed "s|$out/||"
} >"$out/summary.md"
cat "$out/summary.md"
echo "perf-baseline: raw results in $out"
[ "$fail" = 0 ] || { echo "perf-baseline: one or more runs FAILED (see messages above)" >&2; exit 1; }
