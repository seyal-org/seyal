#!/bin/sh
# scripts/load-runs.sh [runs] [hogs]: runs the whole test suite under niced CPU hogs and prints
# one line per run with the failing tests (flake finder). Output logs go to $OUT (default a temp dir).
set -u
cd "$(dirname "$0")/.." || exit 1
runs=${1:-5}; hogs=${2:-4}
OUT=${OUT:-$(mktemp -d)}
pids=
i=0
while [ $i -lt "$hogs" ]; do nice -n 5 sh -c 'while :; do :; done' & pids="$pids $!"; i=$((i+1)); done
trap 'kill $pids 2>/dev/null' EXIT INT TERM
n=1
while [ $n -le "$runs" ]; do
    scripts/test.sh --release --locked --workspace --no-fail-fast >"$OUT/run$n.log" 2>&1
    fails=$(grep -E '^test .* FAILED$' "$OUT/run$n.log" | sed 's/^test //; s/ \.\.\. FAILED//' | tr '\n' ' ')
    echo "run $n: ${fails:-all passed}"
    n=$((n+1))
done
echo "logs: $OUT"
