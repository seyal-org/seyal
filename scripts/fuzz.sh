#!/bin/sh
# Longer deterministic fuzz campaign (F17): the same `fuzz_*` test binaries `make test` runs with
# a few hundred cases each, scaled up. Not part of the per-commit path.
#   make fuzz                          FUZZ_SCALE=40 (about 40x the per-commit cases, a few minutes)
#   FUZZ_SEED=0x1234 make fuzz         another seed (the seed of every target is printed)
#   FUZZ_SCALE=400 make fuzz           longer; FUZZ_ITERS=N sets the cases per target directly
#   FUZZ_CASE=0x<case> scripts/fuzz.sh fuzz_terminal   replay one failing case of one binary
# A failure prints `FUZZ FAILURE target=.. seed=.. case=..`, saves the input under
# target/tmp/fuzz-failures/ and names the replay command. Overflow checks are on, so arithmetic
# that wraps in release builds fails here. Details: docs/fuzzing.md.
set -eu
cd "$(dirname "$0")/.."
export FUZZ_SCALE=${FUZZ_SCALE:-40}
# The engine has its safety checks here too (an out-of-bounds write is a panic, not silent
# corruption): a separate build of it is linked. SEYAL_ENGINE_OPTIMIZE=Debug fuzzes it unoptimised.
# fuzz_terminal asks the linked engine for its mode and fails if it is not this one.
SEYAL_ENGINE_EXPECT=${SEYAL_ENGINE_OPTIMIZE:-ReleaseSafe}
# (A GHOSTTY_DIR for with-zig.sh only keeps it from building the ordinary engine as well.)
GHOSTTY_DIR=$(GHOSTTY_DIR=unused sh crates/seyal-core/scripts/with-zig.sh sh scripts/engine-source.sh "$SEYAL_ENGINE_EXPECT")
export SEYAL_ENGINE_EXPECT GHOSTTY_DIR
export CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true
if [ "$#" -gt 0 ]; then bins="$*"; else
    bins="fuzz_protocol fuzz_terminal fuzz_stores fuzz_text fuzz_paths fuzz_runtime fuzz_agents fuzz_browser"
fi
args=
for b in $bins; do args="$args --test $b"; done
echo "fuzz: scale=$FUZZ_SCALE seed=${FUZZ_SEED:-default} iters=${FUZZ_ITERS:-per-target} case=${FUZZ_CASE:-none} binaries: $bins"
# shellcheck disable=SC2086
exec scripts/test.sh --release --locked -p seyal-core $args -- --nocapture --test-threads=2
