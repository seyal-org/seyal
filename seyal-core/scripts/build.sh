#!/bin/sh
# Builds everything in release mode. Zig downloads Ghostty's dependencies while
# building, and its downloader times out on some networks where curl works. When
# a build fails on a download, this fetches that one file with curl, hands it to
# Zig, and builds again. Needs zig on PATH: run it through scripts/with-zig.sh.
set -eu
cd "$(dirname "$0")/.."

log=$(mktemp)
dep_dir=
trap 'rm -f "$log"; [ -z "$dep_dir" ] || rm -rf "$dep_dir"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
tried=""

while :; do
    # The status goes through a file because a pipe hides it.
    { if cargo build --release --locked 2>&1; then echo 0 > "$log.status"; else echo $? > "$log.status"; fi; } | tee "$log"
    status=$(cat "$log.status"); rm -f "$log.status"
    [ "$status" = 0 ] && exit 0

    # Zig names the package it could not download: `.url = "https://..."`.
    url=$(grep -oE '\.url = "https://[^"]+"' "$log" | head -n 1 | cut -d'"' -f2 || true)
    if [ -z "$url" ]; then
        echo "==> the build failed for a reason other than a download" >&2
        exit "$status"
    fi
    case " $tried " in
        *" $url "*) echo "==> $url still fails after fetching it by hand" >&2; exit "$status" ;;
    esac
    tried="$tried $url"
    # A private directory: a predictable name in a shared /tmp can be a link made by someone else.
    dep_dir=$(mktemp -d)
    file="$dep_dir/${url##*/}"
    echo "==> fetching $url with curl, then handing it to Zig" >&2
    curl -fL --retry 5 --retry-all-errors --progress-bar -o "$file" "$url"
    zig fetch "$file"
    rm -rf "$dep_dir"
done
