#!/bin/sh
# Soft limit on Rust file length: fails when a *.rs file exceeds SEYAL_MAX_LINES (default 1500)
# unless scripts/file-size-allowlist.txt caps it higher, with a justification. Scans the
# directories given as arguments, or the whole repository by default (target/ and worktrees/ skipped).
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
limit=${SEYAL_MAX_LINES:-1500}
allow="$root/scripts/file-size-allowlist.txt"
base="$root/scripts/file-size-baseline.txt"
[ "$#" -gt 0 ] || set -- .
status=0
for dir in "$@"; do
    # Vendored upstream sources keep their upstream structure and are checked by their own provenance.
    for file in $(find "$root/$dir" \( -name target -o -name worktrees -o -name .tools -o -name third_party \) -prune -o -name '*.rs' -print); do
        lines=$(wc -l <"$file" | tr -d ' ')
        rel=${file#"$root"/}; rel=${rel#./}
        cap=$(grep -v '^#' "$allow" | awk -v f="$rel" '$1 == f { print $2 }')
        [ -n "$cap" ] || cap=$limit
        if [ "$lines" -gt 500 ]; then # review (500) / justify (1000) prompts; never fail
            was=$(grep -v '^#' "$base" | awk -v f="$rel" '$1 == f { print $2 }')
            if [ -z "$was" ] || [ "$lines" -gt "$was" ]; then
                [ "$lines" -gt 1000 ] && tier="justify its structure in the PR" || tier="review its structure"
                echo "note: $rel: $lines lines (baseline ${was:-none}); $tier" >&2
            fi
        fi
        if [ "$lines" -gt "$cap" ]; then
            echo "$rel: $lines lines (limit $cap); split it into cohesive modules" >&2
            status=1
        fi
    done
done
[ "$status" = 0 ] && echo "file sizes ok (limit $limit)"
exit $status
