#!/bin/sh
# Prepares the terminal engine source: the commit in engine-patches/COMMIT plus the patches there,
# in .tools/engine-src-<tree prefix>, checked against the git tree hash in engine-patches/TREE. The cargo config
# points GHOSTTY_SOURCE_DIR at that directory. Does nothing when it is already in place.
set -eu
cd "$(dirname "$0")/.."
here=$PWD
# Git variables set by a hook would point these commands at the outer repository.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
commit=$(cat engine-patches/COMMIT)
tree=$(cat engine-patches/TREE)
# The tree is in the name so that a changed patch set changes GHOSTTY_SOURCE_DIR, which makes cargo
# rebuild the engine. Both cargo configs name it.
dir=.tools/engine-src-$(printf %.12s "$tree")
for config in .cargo/config.toml ../../.cargo/config.toml; do
    [ ! -f "$config" ] || grep -q "${dir##*/}\"" "$config" ||
        { echo "$config does not name ${dir##*/} (engine-patches/TREE)" >&2; exit 1; }
done

# The index must be exactly the recorded tree, with no change or stray file in the checkout.
ready() {
    [ -d "$1/.git" ] &&
        [ "$(git -C "$1" write-tree 2>/dev/null)" = "$tree" ] &&
        git -C "$1" -c core.autocrlf=false diff --quiet &&
        [ -z "$(git -C "$1" ls-files --others --exclude-standard)" ]
}

if ready "$dir"; then exit 0; fi

mkdir -p .tools
tmp=$(mktemp -d "$here/.tools/engine-src.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
echo "==> preparing the terminal engine source in crates/seyal-core/$dir" >&2
git -C "$tmp" init -q
git -C "$tmp" fetch -q --depth 1 --no-tags https://github.com/ghostty-org/ghostty "$commit"
git -C "$tmp" -c core.autocrlf=false checkout -q --detach FETCH_HEAD
git -C "$tmp" -c core.autocrlf=false apply --index --whitespace=nowarn "$here"/engine-patches/*.patch
got=$(git -C "$tmp" write-tree)
if [ "$got" != "$tree" ]; then
    echo "patched engine tree is $got, expected $tree (engine-patches/TREE); not using it" >&2
    exit 1
fi
rm -rf "$dir"
# Another build may have put it there meanwhile; that one is checked like any other.
mv "$tmp" "$dir" 2>/dev/null || true
# If $dir reappeared first, mv put our copy inside it.
rm -rf "$dir/${tmp##*/}"
ready "$dir" || { echo "could not put the engine source in crates/seyal-core/$dir" >&2; exit 1; }
