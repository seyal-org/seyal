#!/bin/sh
# Builds the terminal engine from the source pinned in engine-pin/ and prints the directory it is
# installed in: .tools/engine-<tree prefix>-zig<version>-<mode>. Cargo links the static library
# there through GHOSTTY_DIR. Does nothing when it is already in place.
#   engine-source.sh [ReleaseFast|ReleaseSafe|Debug|ReleaseSmall]   (default ReleaseFast)
# Needs the pinned Zig on PATH: run it through scripts/with-zig.sh. The first build fetches the
# source and the Zig packages; all are checked against engine-pin/ before use, and Zig itself is
# not allowed to fetch. It builds for this machine's platform; to link another build of the engine
# set GHOSTTY_DIR yourself.
set -eu
cd "$(dirname "$0")/.."
here=$PWD
# Git variables set by a hook would point these commands at the outer repository.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
mode=${1:-ReleaseFast}
case "$mode" in ReleaseFast | ReleaseSafe | Debug | ReleaseSmall) ;; *) echo "unknown engine mode $mode" >&2; exit 2 ;; esac
commit=$(cat engine-pin/COMMIT)
tree=$(cat engine-pin/TREE)
zig_version=$(sed -n 's/^VERSION=//p' scripts/with-zig.sh)
# Everything that changes the library is in the name, so that a change moves GHOSTTY_DIR, which
# makes cargo link again. Both cargo configs name the ReleaseFast one.
stem=engine-$(printf %.12s "$tree")-zig$zig_version
for config in .cargo/config.toml ../../.cargo/config.toml; do
    [ ! -f "$config" ] || grep -q "/$stem-ReleaseFast\"" "$config" ||
        { echo "$config does not name $stem-ReleaseFast (engine-pin/TREE, scripts/with-zig.sh)" >&2; exit 1; }
done
prefix=.tools/$stem-$mode

sha() { if command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1"; else sha256sum "$1"; fi | cut -d' ' -f1; }
# What the installed library was built from, for which platform, and its hash. A checkout shared
# with a container holds another platform's library: that one is rebuilt.
stamp() { printf 'commit=%s\ntree=%s\nzig=%s\nmode=%s\nplatform=%s\nsha256=%s\n' "$commit" "$tree" "$zig_version" "$mode" "$(uname -sm)" "$(sha "$1/lib/libghostty-vt.a")"; }
built() { [ -f "$1/lib/libghostty-vt.a" ] && [ -f "$1/include/ghostty/vt.h" ] && [ "$(cat "$1/BUILT" 2>/dev/null || true)" = "$(stamp "$1")" ]; }
if built "$prefix"; then echo "$here/$prefix"; exit 0; fi

[ "$(zig version 2>/dev/null || true)" = "$zig_version" ] || { echo "Zig $zig_version is not on PATH; run this through scripts/with-zig.sh" >&2; exit 1; }
mkdir -p .tools
tmp=$(mktemp -d "$here/.tools/engine.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# The index must be exactly the recorded tree, with no change or stray file in the checkout.
source_ready() {
    [ -d "$1/.git" ] &&
        [ "$(git -C "$1" write-tree 2>/dev/null)" = "$tree" ] &&
        git -C "$1" -c core.autocrlf=false diff --quiet &&
        [ -z "$(git -C "$1" ls-files --others --exclude-standard)" ]
}
# Moves $1 to $2, replacing what is there. If another build put its own there first, mv leaves ours
# inside it; the caller checks the result either way.
place() { rm -rf "$2"; mv "$1" "$2" 2>/dev/null || true; rm -rf "$2/${1##*/}"; }

src=.tools/engine-src-$(printf %.12s "$tree")
if ! source_ready "$src"; then
    echo "==> fetching the terminal engine source into crates/seyal-core/$src" >&2
    git -C "$tmp" init -q src.new
    git -C "$tmp/src.new" fetch -q --depth 1 --no-tags https://github.com/ghostty-org/ghostty "$commit"
    git -C "$tmp/src.new" -c core.autocrlf=false checkout -q --detach FETCH_HEAD
    got=$(git -C "$tmp/src.new" write-tree)
    [ "$got" = "$tree" ] || { echo "the engine source tree is $got, expected $tree (engine-pin/TREE); not using it" >&2; exit 1; }
    place "$tmp/src.new" "$src"
    source_ready "$src" || { echo "could not put the engine source in crates/seyal-core/$src" >&2; exit 1; }
fi

# The Zig packages, unpacked afresh for each build into directories named by their Zig hash. curl
# fetches them because Zig's own downloader fails on networks where curl works.
mkdir -p .tools/engine-packages "$tmp/packages" "$tmp/zig"
ZIG_GLOBAL_CACHE_DIR=$tmp/zig
export ZIG_GLOBAL_CACHE_DIR
while read -r file sum hash; do
    case "$file" in '' | '#'*) continue ;; esac
    archive=.tools/engine-packages/$file
    if [ ! -f "$archive" ] || [ "$(sha "$archive")" != "$sum" ]; then
        echo "==> fetching $file" >&2
        curl -fsSL --retry 5 --retry-all-errors -o "$tmp/$file" "https://deps.files.ghostty.org/$file" </dev/null
        got=$(sha "$tmp/$file")
        [ "$got" = "$sum" ] || { echo "checksum mismatch for $file (got $got); not using it" >&2; exit 1; }
        mv "$tmp/$file" "$archive"
    fi
    got=$(cd "$tmp" && zig fetch "$here/$archive" 2>"$tmp/fetch.log" </dev/null) || { cat "$tmp/fetch.log" >&2; exit 1; }
    [ "$got" = "$hash" ] || { echo "Zig hash of $file is $got, expected $hash (engine-pin/PACKAGES)" >&2; exit 1; }
    mkdir "$tmp/packages/$hash"
    tar -xzf "$archive" -C "$tmp/packages/$hash" --strip-components 1
done < engine-pin/PACKAGES

# `baseline`: without it Zig emits instructions of this machine's CPU, and the binaries fail on
# older ones. The global cache must be new and empty (the engine's packaging notes ask for it).
echo "==> building the terminal engine ($mode) into crates/seyal-core/$prefix (one time)" >&2
rm -rf "$tmp/zig"; mkdir "$tmp/zig"
(cd "$src" && zig build -Demit-lib-vt=true "-Doptimize=$mode" -Dcpu=baseline -Demit-xcframework=false \
    -Dapp-runtime=none --system "$tmp/packages" --cache-dir "$tmp/cache" --prefix "$tmp/out" >&2 </dev/null)
[ -f "$tmp/out/lib/libghostty-vt.a" ] || { echo "the engine build produced no static library" >&2; exit 1; }
# Only the static library is linked; a shared one beside it must never be picked up.
rm -f "$tmp"/out/lib/libghostty-vt.so* "$tmp"/out/lib/libghostty-vt*.dylib
stamp "$tmp/out" > "$tmp/out/BUILT"
place "$tmp/out" "$prefix"
built "$prefix" || { echo "could not put the engine in crates/seyal-core/$prefix" >&2; exit 1; }
echo "$here/$prefix"
