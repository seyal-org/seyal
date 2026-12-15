#!/bin/sh
# rustfmt --check on every Rust source file, including modules declared inside macros
# (`runtime_modules!` in crates/seyal-core/src/lib.rs) that `cargo fmt` does not reach.
set -eu
cd "$(dirname "$0")/.."
bad=0
for f in $(find crates/seyal-protocol crates/seyal-client crates/seyal-browser crates/seyal-core crates/seyal-term -name '*.rs' -not -path '*/target/*'); do
    rustfmt --edition 2024 --check "$f" >/dev/null 2>&1 || { echo "not rustfmt-clean: $f" >&2; bad=1; }
done
[ "$bad" = 0 ] && echo "rustfmt: every source file is formatted"
exit "$bad"
