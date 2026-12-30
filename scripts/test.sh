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
host=$(rustc -vV | sed -n 's/^host: //p')
var="CARGO_TARGET_$(printf %s "$host" | tr 'a-z-' 'A-Z_')_RUNNER"
export "$var=$PWD/scripts/test-runner.sh"
common="--release --locked --no-fail-fast"
# Tests that return early for a missing tool (docker, vim, ...) append here (scripts/test-runner.sh);
# the count is printed at the end so a skip is never mistaken for a pass.
mkdir -p target
SEYAL_SKIP_LOG=$(mktemp "$PWD/target/skipped-tests.XXXXXX")
export SEYAL_SKIP_LOG
summary() {
    rc=$?
    if skips=$(cat "$SEYAL_SKIP_LOG"); then
        if [ -n "$skips" ]; then
            n=$(printf '%s\n' "$skips" | wc -l | tr -d ' ')
            echo "SEYAL-TEST-SKIPPED-TOTAL: $n test(s) skipped for a missing tool or service (they passed without checking):"
            printf '%s\n' "$skips" | sed 's/^/    /'
        else
            echo "SEYAL-TEST-SKIPPED-TOTAL: 0"
        fi
    else
        echo "scripts/test.sh: cannot read skip log $SEYAL_SKIP_LOG" >&2
        if [ "$rc" -eq 0 ]; then rc=1; fi
    fi
    if ! rm -f "$SEYAL_SKIP_LOG"; then
        echo "scripts/test.sh: cannot remove skip log $SEYAL_SKIP_LOG" >&2
        if [ "$rc" -eq 0 ]; then rc=1; fi
    fi
    exit "$rc"
}
trap summary EXIT
# Reference-machine timing budgets that only mean something with the cores to themselves run alone,
# after the rest (not in `hosted`, like the Core benchmark).
solo="-p seyal-term --bin seyal-term -- --ignored --exact --test-threads=1
app::settings_sheet::tests::layout_tests::opening_switching_pages_changing_a_value_and_drawing_stay_inside_their_budgets
app::palette_flow_tests::the_palette_stays_responsive_with_many_panes_and_many_rows"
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
    echo "Hosted suite omits the reference-machine performance budget tests."
    # shellcheck disable=SC2086
    cargo test $common --workspace -- --skip the_daemon_meets_its_startup_latency_idle_flood_and_many_session_budgets
    ;;
*)
    cargo test "$@"
    ;;
esac
