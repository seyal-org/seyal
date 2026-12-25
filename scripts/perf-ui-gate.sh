#!/bin/sh
# Qualify a UI change against its base: build both revisions the same way, then measure them interleaved on
# this machine's real display (docs/performance.md, "UI change qualification"). Report only.
#   scripts/perf-ui-gate.sh [--base REV] [--cand REV] [--rounds N] [--samples N] [--only LIST] [-- extra ab args]
# Revisions resolve in the checkout you run it from. Defaults: base = merge-base of origin/main and the candidate, candidate = HEAD, rounds 4, samples 6,
# workloads window,window_service. Needs the same Zig/SDK setup as `make run`; builds go to
# worktrees/perf-gate-{base,cand} (git-ignored via .git/info/exclude), never to the working tree.
set -eu
# Builds live beside the repository's other worktrees (<repo>/worktrees/TASK), even when run from a linked one.
common=$(git rev-parse --path-format=absolute --git-common-dir)
repo=$(dirname "$common")
cand=HEAD; base=; rounds=4; samples=6; only=window,window_service
while [ $# -gt 0 ]; do
    case $1 in
    --base) base=$2; shift 2 ;;
    --cand) cand=$2; shift 2 ;;
    --rounds) rounds=$2; shift 2 ;;
    --samples) samples=$2; shift 2 ;;
    --only) only=$2; shift 2 ;;
    --) shift; break ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
git -C "$repo" fetch -q origin main || echo "warning: could not fetch origin/main; the base may be stale" >&2
cand_sha=$(git rev-parse "$cand^{commit}")
[ -n "$base" ] || base=$(git merge-base origin/main "$cand_sha")
base_sha=$(git rev-parse "$base^{commit}")

build() { # name sha
    dir="$repo/worktrees/perf-gate-$1"
    if [ -d "$dir" ]; then
        [ "$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null)" = "$dir" ] || { echo "$dir exists but is not a worktree of this repository; remove it" >&2; exit 1; }
        [ -z "$(git -C "$dir" status --porcelain --untracked-files=no)" ] || { echo "$dir is dirty; remove it with git worktree remove" >&2; exit 1; }
        git -C "$dir" checkout -q --detach "$2"
    else
        git -C "$repo" worktree add -q --detach "$dir" "$2"
    fi
    # A revision from before the engine patches would inherit this checkout's cargo config, and with
    # it the patched engine. Give it the unpatched pinned source instead.
    stock=
    pinned="$repo/crates/seyal-core/engine-patches/COMMIT"
    if [ ! -f "$dir/.cargo/config.toml" ] && [ -f "$repo/.cargo/config.toml" ] && [ -f "$pinned" ]; then
        stock="$repo/worktrees/perf-gate-engine-stock"
        if [ ! -f "$stock/build.zig" ]; then
            git init -q "$stock"
            git -C "$stock" fetch -q --depth 1 --no-tags https://github.com/ghostty-org/ghostty "$(cat "$pinned")"
            git -C "$stock" checkout -q --detach FETCH_HEAD
        fi
    fi
    (cd "$dir" && { [ -z "$stock" ] || export GHOSTTY_SOURCE_DIR="$stock"; } &&
        sh crates/seyal-core/scripts/with-zig.sh sh -c "cd '$dir' && cargo build --release --locked -p seyal-term" >&2)
}
grep -qx '/worktrees/' "$common/info/exclude" 2>/dev/null || { echo "add /worktrees/ to .git/info/exclude first" >&2; exit 1; }
build base "$base_sha"
build cand "$cand_sha"
# Keep the display awake for the run: a sleeping or covered display occludes every launch (the harness refuses those).
caffeinate -d -u -w $$ & caf=$!
trap 'kill $caf 2>/dev/null' EXIT
trap 'exit 130' INT TERM
python3 -I "$(cd "$(dirname "$0")" && pwd)/perf-harness.py" ab --base "$repo/worktrees/perf-gate-base" --cand "$repo/worktrees/perf-gate-cand" \
    --rounds "$rounds" --samples "$samples" --only "$only" "$@"
