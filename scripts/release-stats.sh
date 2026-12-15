#!/bin/sh
# Records adoption from public counters instead of telemetry (docs/design/diagnostics.md).
# Appends one dated row per release asset (GitHub's cumulative download count) to a CSV, so runs
# over time show the trend. With --traffic it also appends the last 14 days of repository clones
# and views, which GitHub keeps for only 14 days and which need push access.
#
#   scripts/release-stats.sh [--repo OWNER/NAME] [--out DIR] [--traffic]
#
# Writes DIR/downloads.csv (date,tag,asset,downloads) and DIR/traffic.csv (date,kind,day,count,
# uniques); DIR defaults to ./release-stats. Needs an authenticated `gh`.
set -eu
repo=
out=release-stats
traffic=no
while [ "$#" -gt 0 ]; do
    case $1 in
    --repo) repo=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    --traffic) traffic=yes; shift ;;
    *) echo "usage: $0 [--repo OWNER/NAME] [--out DIR] [--traffic]" >&2; exit 2 ;;
    esac
done
if [ -z "$repo" ]; then
    url=$(git remote get-url origin)
    repo=$(printf %s "$url" | sed -E 's#^(git@[^:]+:|https?://[^/]+/)##; s#\.git$##')
fi
mkdir -p "$out"
today=$(date -u +%Y-%m-%d)

csv="$out/downloads.csv"
[ -s "$csv" ] || echo "date,tag,asset,downloads" >"$csv"
page=1
rows=0
while :; do
    chunk=$(gh api "repos/$repo/releases?per_page=100&page=$page" \
        --jq ".[] | .tag_name as \$t | .assets[] | \"$today,\(\$t),\(.name),\(.download_count)\"")
    [ -n "$chunk" ] || break
    printf '%s\n' "$chunk" >>"$csv"
    rows=$((rows + $(printf '%s\n' "$chunk" | wc -l)))
    page=$((page + 1))
done
echo "$csv: $rows asset row(s) for $repo on $today"

if [ "$traffic" = yes ]; then
    tcsv="$out/traffic.csv"
    [ -s "$tcsv" ] || echo "date,kind,day,count,uniques" >"$tcsv"
    for kind in clones views; do
        gh api "repos/$repo/traffic/$kind" \
            --jq ".$kind[] | \"$today,$kind,\(.timestamp[:10]),\(.count),\(.uniques)\"" >>"$tcsv"
    done
    echo "$tcsv: clones and views of the last 14 days appended"
fi
