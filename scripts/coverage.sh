#!/bin/sh
# Line coverage per product (needs: cargo install cargo-llvm-cov --locked; rustup component add llvm-tools-preview).
# Tests run hermetically (scripts/test-runner.sh). Usage: scripts/coverage.sh [seyal-core|seyal-term]...
set -eu
cd "$(dirname "$0")/.."
command -v cargo-llvm-cov >/dev/null || { echo "install it first: cargo install cargo-llvm-cov --locked" >&2; exit 1; }
host=$(rustc -vV | sed -n 's/^host: //p')
export "CARGO_TARGET_$(printf %s "$host" | tr 'a-z-' 'A-Z_')_RUNNER=$PWD/scripts/test-runner.sh"
[ $# -gt 0 ] || set -- seyal-core seyal-term
for p in "$@"; do
    echo "== $p"
    cargo llvm-cov --release --locked -p "$p" --summary-only --no-fail-fast
done
