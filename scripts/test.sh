#!/bin/sh
# Hermetic test entry point.
#   scripts/test.sh fast         unit tests + light integration tests of both products (~1-2 min once built)
#   scripts/test.sh full         everything (also the slow binaries in scripts/test-slow.txt)
#   scripts/test.sh hosted       full functional coverage without the machine timing benchmark
#   scripts/test.sh <cargo args> any other `cargo test` arguments, e.g. --release --locked -p seyal-core
# Every test binary runs through scripts/test-runner.sh: private HOME, state directory and socket,
# so nothing here reads or disturbs a running app or the user's real state.
set -eu
cd "$(dirname "$0")/.."
# The terminal engine runs in the daemon on untrusted output, so it is built with Zig's safety
# checks (an out-of-bounds write aborts the daemon instead of corrupting memory; SYS-04). Set
# LIBGHOSTTY_VT_SYS_OPTIMIZE (ReleaseFast, Debug, ...) to build it another way.
LIBGHOSTTY_VT_SYS_OPTIMIZE=${LIBGHOSTTY_VT_SYS_OPTIMIZE:-ReleaseSafe}
export LIBGHOSTTY_VT_SYS_OPTIMIZE
host=$(rustc -vV | sed -n 's/^host: //p')
var="CARGO_TARGET_$(printf %s "$host" | tr 'a-z-' 'A-Z_')_RUNNER"
export "$var=$PWD/scripts/test-runner.sh"
common="--release --locked --no-fail-fast"
# Tests that return early for a missing tool (docker, vim, ...) append here (scripts/test-runner.sh);
# the count is printed at the end so a skip is never mistaken for a pass.
mkdir -p target
SEYAL_SKIP_LOG="$PWD/target/skipped-tests.$$.log" # one file per run: concurrent runs do not mix
export SEYAL_SKIP_LOG
# older runs' logs would pile up in target/
for old in "$PWD"/target/skipped-tests.*.log; do [ -e "$old" ] && [ "$old" != "$SEYAL_SKIP_LOG" ] && rm -f "$old"; done
: > "$SEYAL_SKIP_LOG"
summary() {
    n=$(wc -l < "$SEYAL_SKIP_LOG" | tr -d ' ')
    if [ "$n" -gt 0 ]; then
        echo "SEYAL-TEST-SKIPPED-TOTAL: $n test(s) skipped for a missing tool or service (they passed without checking; details in $SEYAL_SKIP_LOG):"
        sed 's/^/    /' "$SEYAL_SKIP_LOG"
    else
        echo "SEYAL-TEST-SKIPPED-TOTAL: 0"
    fi
}
trap summary EXIT
# Reference-machine timing budgets that only mean something with the cores to themselves run alone,
# after the rest (not in `hosted`, like the Core benchmark).
solo="-p seyal-term --bin seyal-term -- --ignored --exact app::settings_sheet::tests::layout_tests::opening_switching_pages_changing_a_value_and_drawing_stay_inside_their_budgets"
case "${1:-full}" in
fast)
    # shellcheck disable=SC2086
    cargo test $common --workspace --lib --bins
    for pkg in seyal-protocol seyal-client seyal-browser seyal-core seyal-term; do
        args=
        for f in "crates/$pkg"/tests/*.rs; do
            [ -e "$f" ] || continue
            t=$(basename "$f" .rs)
            grep -qE "^crates/$pkg/$t( |\$)" scripts/test-slow.txt || args="$args --test $t"
        done
        # shellcheck disable=SC2086
        cargo test $common -p "$pkg" $args
    done
    # shellcheck disable=SC2086
    cargo test $common $solo
    ;;
full)
    # shellcheck disable=SC2086
    cargo test $common --workspace
    # shellcheck disable=SC2086
    cargo test $common $solo
    ;;
hosted)
    # Timing budgets calibrated on reference machines are sensitive to shared runner load.
    echo "Hosted suite omits the reference-machine performance budget test."
    # shellcheck disable=SC2086
    cargo test $common --workspace -- --skip the_daemon_meets_its_startup_latency_idle_flood_and_many_session_budgets
    ;;
*)
    cargo test "$@"
    ;;
esac
