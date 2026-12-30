#!/bin/sh
# Picture for the blog post on agents working together: four stand-in agents with synthetic text.
# Usage: docs/screens/blog/agents.sh OUT.png   (after cargo build --release -p seyal-term)
# The title bar is cut off afterwards: it shows the shortcut of the platform that rendered it.
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
term="${SEYAL_TERM:-$root/target/release/seyal-term}"
out=$1
h=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$h"' EXIT
mkdir "$h/storefront" && git -C "$h/storefront" init -q -b main
git -C "$h/storefront" -c user.name=demo -c user.email=demo@example.com commit -q --allow-empty -m init
python3 -I - "$h" "$out" <<'PY'
import json, sys
from pathlib import Path
h, out = Path(sys.argv[1]), sys.argv[2]
G, Y, OK, NO = '\033[32m●\033[0m', '\033[33m●\033[0m', '\033[32m✓\033[0m', '\033[31m✗\033[0m'
B, Z = '\033[1m', '\033[0m'
text = {
    'lead': f"{B}Add discount codes to checkout{Z}\n\nSplit into three tasks:\n  {G} tests    done, 1 of 15 fails\n  {Y} review   reading the code\n  {Y} docs     waiting for you\n\nFixing the rounding bug that tests found.\n",
    'tests': f"{B}Write tests for discount codes{Z}\n\n{OK} 10% off one item\n{OK} only one code per order\n{OK} an expired code is refused\n{NO} 15% off 9.99 rounds down\n\nSent to lead: 14 pass, 1 fails\n",
    'review': f"{B}Review the discount code change{Z}\n\nRead discount.ts\nRead total.ts\n\nChecking an empty cart with a code...\n",
    'docs': f"{B}Update the checkout guide{Z}\n\nThe guide still says codes are not\nsupported.\n\n\033[33mReplace that section? (y/n){Z}\n",
}
for name, body in text.items():
    (h / f'{name}.txt').write_text(body)
    (h / f'{name}.sh').write_text(f"cat '{h}/{name}.txt'; sleep 60\n")
def start(name, **more):
    return {'action': 'agent.start', 'params': {'name': name, 'kind': 'custom', 'argv': ['/bin/bash', f'{h}/{name}.sh'], 'cwd': f'{h}/storefront', **more}}
def report(name, state, message):
    return {'action': 'agent.report', 'params': {'agent': name, 'state': state, 'message': message, 'seq': 1}}
def split(name, anchor, way):
    return start(name, placement='split', dir=way, parent='lead', **{'from': anchor})
wait = {'wait_ms': 500}
steps = [start('lead'), wait,
         split('tests', 'lead', 'right'), wait, split('review', 'lead', 'down'), wait, split('docs', 'tests', 'down'), wait,
         report('lead', 'working', 'Fixing the rounding bug'), report('tests', 'done', '14 pass, 1 fails'),
         report('review', 'working', 'Checking an empty cart'), report('docs', 'blocked', 'Replace that section?'),
         {'wait_ms': 700}, {'snapshot': out}]
(h / 'scene.json').write_text(json.dumps(steps))
PY
env -i HOME="$h" PATH=/usr/bin:/bin SHELL=/bin/bash LANG=C.UTF-8 "$term" --snapshot "$h/last.png" --size 1360x640 --scale 2 --script "$h/scene.json"
