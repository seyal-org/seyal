#!/bin/sh
# Optional: run the suite through cargo-nextest (one process per test) with the same private
# HOME/state/socket isolation as scripts/test.sh. Needs `cargo install cargo-nextest --locked`
# (a development tool, not a dependency of any crate). scripts/test.sh stays the reference runner.
#   scripts/test-nextest.sh -p seyal-core --test packs
#   scripts/test-nextest.sh --workspace
# Arguments go to `cargo nextest run`. Doctests are not run by nextest: use scripts/test.sh for them.
set -eu
cd "$(dirname "$0")/.."
if ! cargo nextest --version >/dev/null 2>&1; then
    echo "test-nextest: cargo-nextest is not installed (cargo install cargo-nextest --locked)" >&2
    exit 2
fi
host=$(rustc -vV | sed -n 's/^host: //p')
var="CARGO_TARGET_$(printf %s "$host" | tr 'a-z-' 'A-Z_')_RUNNER"
# Each test process goes through test-runner.sh, which creates and removes its own private root.
export "$var=$PWD/scripts/test-runner.sh"
mkdir -p target
SEYAL_SKIP_LOG="$PWD/target/skipped-tests.$$.log"
export SEYAL_SKIP_LOG
: > "$SEYAL_SKIP_LOG"
trap 'echo "SEYAL-TEST-SKIPPED-TOTAL: $(wc -l < "$SEYAL_SKIP_LOG" | tr -d " ")"; rm -f "$SEYAL_SKIP_LOG"' EXIT
cargo nextest run --locked --no-fail-fast "$@"
